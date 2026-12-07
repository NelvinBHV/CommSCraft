//! The screen over the graphics pipeline ([MS-RDPEGFX] 20240423) on the dynamic channels
//! (`drdynvc`, [MS-RDPEDYC]): the way the Windows sharer draws (observed in the lab) and the
//! only one the Windows viewer took – it closed the session on bitmap updates ("RDP stack
//! closed the connection", observed in the lab) and stayed while nothing was drawn.
//!
//! IronRDP's dynamic channel server opens the pipeline; once the viewer's capabilities are
//! confirmed, one surface is created and mapped to the output. Frames are ours: between
//! StartFrame and EndFrame each changed 64 × 64 tile goes out as its own Wire To Surface 1 PDU
//! with an RDP 6.0 planar bitmap (`RDPGFX_CODECID_PLANAR`, §2.2.2.1, top row first), so a small
//! change costs a small frame; the Windows sharer sends small tiles too (observed in the lab).
//! The viewer's Frame Acknowledge PDUs (§2.2.2.13) hold frames back while it is behind; the
//! newest frame follows.
//!
//! When the screen is exactly as large as the desktop the viewer announced, the surface gets
//! one black row more: the Windows viewer closed the pipeline right after the reset at that
//! size and took every other one (observed in the lab; inference: a quirk of the viewer).

use ironrdp_core::{encode_vec, Encode, EncodeResult, WriteCursor};
use ironrdp_dvc::{encode_dvc_messages, DrdynvcServer, DvcEncode, DvcMessage};
use ironrdp_egfx::pdu::{
    CapabilitiesAdvertisePdu, CapabilitySet, Codec1Type, EndFramePdu, GfxPdu, PixelFormat,
    StartFramePdu, Timestamp, WireToSurface1Pdu,
};
use ironrdp_egfx::server::{GraphicsPipelineHandler, GraphicsPipelineServer};
use ironrdp_graphics::rdp6::{BgrAChannels, BitmapStreamEncoder, RgbAChannels};
use ironrdp_graphics::zgfx::{wrap_uncompressed, CompressionMode};
use ironrdp_pdu::gcc::{Monitor, MonitorFlags};
use ironrdp_pdu::geometry::ExclusiveRectangle;
use ironrdp_svc::{server_encode_svc_messages, ChannelFlags, SvcMessage, SvcProcessor as _};

use crate::{Error, Format, FrameError};

/// The tile edge: each changed tile of this size goes out in its own PDU.
const GFX_TILE: usize = 64;

/// Frames sent and not yet acknowledged before the next waits (design).
const IN_FLIGHT: u32 = 2;

/// Frames held back without an acknowledgement before sending resumes anyway (about two
/// seconds at ten frames a second; design: an acknowledgement in a form not read here must not
/// stop the picture).
const PATIENCE: u32 = 20;

/// SUSPEND_FRAME_ACKNOWLEDGEMENT in a Frame Acknowledge PDU's queueDepth ([MS-RDPEGFX]
/// §2.2.2.13): the viewer stops acknowledging, frames go out unthrottled.
const SUSPEND: u32 = 0xFFFF_FFFF;

/// An RDPGFX PDU in its ZGFX segment, as a message on the pipeline's channel.
struct Wrapped(Vec<u8>);

impl Encode for Wrapped {
    fn encode(&self, dst: &mut WriteCursor<'_>) -> EncodeResult<()> {
        dst.write_slice(&self.0);
        Ok(())
    }

    fn name(&self) -> &'static str {
        "RDPGFX"
    }

    fn size(&self) -> usize {
        self.0.len()
    }
}

impl DvcEncode for Wrapped {}

/// The frame and queue depth of a Frame Acknowledge PDU ([MS-RDPEGFX] §2.2.2.13, p. 28:
/// header cmdId 0x000D, then queueDepth, frameId, totalFramesDecoded) when `payload` is a Data
/// PDU ([MS-RDPEDYC] §2.2.3.2: Cmd 0x3, cbChId, ChannelId) on `channel` that carries one.
fn acknowledged(payload: &[u8], channel: u32) -> Option<(u32, u32)> {
    let (&head, rest) = payload.split_first()?;
    if head >> 4 != 0x3 {
        return None;
    }
    let id_len = match head & 0x3 {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => return None,
    };
    let id = rest
        .get(..id_len)?
        .iter()
        .rev()
        .fold(0u32, |id, b| (id << 8) | u32::from(*b));
    if id != channel {
        return None;
    }
    let pdu = rest.get(id_len..)?;
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(pdu.get(at..at + 4)?.try_into().ok()?))
    };
    let cmd = u16::from_le_bytes(pdu.get(..2)?.try_into().ok()?);
    if cmd != 0x000D || u32_at(4)? < 20 {
        return None;
    }
    Some((u32_at(12)?, u32_at(8)?))
}

/// The pipeline's callbacks: nothing to do here, the sharer polls the pipeline's state.
struct Handler;

impl GraphicsPipelineHandler for Handler {
    fn capabilities_advertise(&mut self, _pdu: &CapabilitiesAdvertisePdu) {}
    fn on_ready(&mut self, _negotiated: &CapabilitySet) {}
}

/// The dynamic channels on the static channel `drdynvc` with the graphics pipeline.
pub(crate) struct Gfx {
    /// The MCS ID of `drdynvc`.
    channel: u16,
    initiator: u16,
    dvc: DrdynvcServer,
    /// The surface's size.
    width: u16,
    height: u16,
    /// The screen's height (at most the surface's).
    screen_height: u16,
    surface: Option<u16>,
    /// The next frame's ID; the last sent and the last acknowledged (none before the first).
    next_frame: u32,
    sent: Option<u32>,
    acked: Option<u32>,
    /// The viewer suspended its acknowledgements.
    suspended: bool,
    /// Frames held back since the last acknowledgement.
    waiting: u32,
    /// The last frame sent (with the extra row), top row first, `width × 4` bytes per row;
    /// empty before the first.
    last: Vec<u8>,
    clock: u32,
}

impl Gfx {
    /// The pipeline for a screen of `size`; `requested` is the desktop size in the viewer's
    /// Client Core Data ([MS-RDPBCGR] v20260309 §2.2.1.3.2).
    pub(crate) fn new(
        channel: u16,
        initiator: u16,
        size: (u16, u16),
        requested: (u16, u16),
    ) -> Self {
        let (width, screen_height) = size;
        // The Windows viewer closed the pipeline right after Reset Graphics whenever the screen
        // had exactly the size it asked for (200 × 200), and took 160 × 120, 200 × 240 and
        // 240 × 200 (observed in the lab; the cause is open). Such a screen gets a surface one
        // row taller; the extra row stays black.
        let height = if size == requested {
            screen_height.saturating_add(1)
        } else {
            screen_height
        };
        // Uncompressed ZGFX segments (§2.2.5.1); our frames are wrapped the same way, so the
        // bulk compressor's history is never needed.
        let mut pipeline =
            GraphicsPipelineServer::with_compression(Box::new(Handler), CompressionMode::Never);
        pipeline.set_output_dimensions(width, height);
        Gfx {
            channel,
            initiator,
            dvc: DrdynvcServer::new().with_dynamic_channel(pipeline),
            width,
            height,
            screen_height,
            surface: None,
            next_frame: 0,
            sent: None,
            acked: None,
            suspended: false,
            waiting: 0,
            last: Vec::new(),
            clock: 0,
        }
    }

    pub(crate) fn channel(&self) -> u16 {
        self.channel
    }

    /// Whether frames go out over the pipeline (its surface exists).
    pub(crate) fn ready(&self) -> bool {
        self.surface.is_some()
    }

    /// The next frame goes out even when nothing changed (the viewer asked for a refresh).
    pub(crate) fn invalidate(&mut self) {
        self.last.clear();
    }

    fn wire(&self, messages: Vec<SvcMessage>) -> Result<Vec<Vec<u8>>, Error> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        server_encode_svc_messages(messages, self.channel, self.initiator)
            .map(|b| vec![b])
            .map_err(|e| crate::protocol("dynamic channels", e))
    }

    /// The dynamic channels' Capabilities Request (once the session is active).
    pub(crate) fn start(&mut self) -> Result<Vec<Vec<u8>>, Error> {
        let messages = self
            .dvc
            .start()
            .map_err(|e| crate::protocol("dynamic channels", e))?;
        self.wire(messages)
    }

    /// A reassembled message of the viewer on `drdynvc`.
    pub(crate) fn on_message(&mut self, payload: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
        if let Some(id) = self.dvc.get_channel_id_by_type::<GraphicsPipelineServer>() {
            if let Some((frame, depth)) = acknowledged(payload, id) {
                self.on_ack(frame, depth);
            }
        }
        let messages = self
            .dvc
            .process(payload)
            .map_err(|e| crate::protocol("dynamic channels", e))?;
        let mut out = self.wire(messages)?;
        if self.surface.is_none() {
            out.extend(self.create_surface()?);
        } else {
            out.extend(self.drain()?);
        }
        Ok(out)
    }

    /// The pipeline's queued PDUs, as `drdynvc` data on the pipeline's channel.
    fn drain(&mut self) -> Result<Vec<Vec<u8>>, Error> {
        let Some(id) = self.dvc.get_channel_id_by_type::<GraphicsPipelineServer>() else {
            return Ok(Vec::new());
        };
        let Some(mut pipeline) = self.dvc.dvc_by_id_mut::<GraphicsPipelineServer>(id) else {
            return Ok(Vec::new());
        };
        let messages = pipeline.processor_mut().drain_output();
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let messages = encode_dvc_messages(id, messages, ChannelFlags::empty())
            .map_err(|e| crate::protocol("graphics pipeline", e))?;
        self.wire(messages)
    }

    /// Once the capabilities are confirmed: Reset Graphics, the surface and its mapping.
    fn create_surface(&mut self) -> Result<Vec<Vec<u8>>, Error> {
        let Some(id) = self.dvc.get_channel_id_by_type::<GraphicsPipelineServer>() else {
            return Ok(Vec::new());
        };
        let Some(mut pipeline) = self.dvc.dvc_by_id_mut::<GraphicsPipelineServer>(id) else {
            return Ok(Vec::new());
        };
        let pipeline = pipeline.processor_mut();
        if !pipeline.is_ready() {
            return Ok(Vec::new());
        }
        // Reset Graphics with the screen as the one, primary monitor (TS_MONITOR_DEF, bounds
        // inclusive, [MS-RDPEGFX] 20260511 §2.2.2.14, p. 29; inference: the Windows viewer
        // closed the pipeline on a Reset Graphics without a monitor, observed in the lab).
        pipeline.resize_with_monitors(
            self.width,
            self.height,
            vec![Monitor {
                left: 0,
                top: 0,
                right: i32::from(self.width) - 1,
                bottom: i32::from(self.height) - 1,
                flags: MonitorFlags::PRIMARY,
            }],
        );
        // ARGB, as the Windows sharer creates its surface (observed in the lab).
        let surface = pipeline
            .create_surface_with_format(self.width, self.height, PixelFormat::ARgb)
            .ok_or_else(|| Error::Protocol("graphics surface refused".into()))?;
        if !pipeline.map_surface_to_output(surface, 0, 0) {
            return Err(Error::Protocol("graphics surface not mapped".into()));
        }
        self.surface = Some(surface);
        self.last.clear();
        self.drain()
    }

    /// A Frame Acknowledge PDU: the frame and anything before it arrived.
    fn on_ack(&mut self, frame: u32, depth: u32) {
        self.suspended = depth == SUSPEND;
        let Some(sent) = self.sent else {
            return;
        };
        let newer = match self.acked {
            Some(acked) => frame.wrapping_sub(acked) <= sent.wrapping_sub(acked),
            None => true,
        };
        if newer {
            self.acked = Some(frame);
            self.waiting = 0;
        }
    }

    /// Whether the viewer keeps up: few frames unacknowledged, acknowledgements suspended, or
    /// none for a while.
    fn may_send(&mut self) -> bool {
        let Some(sent) = self.sent else {
            return true;
        };
        let in_flight = match self.acked {
            Some(acked) => sent.wrapping_sub(acked),
            // Frames count from 0: every frame up to `sent` is outstanding.
            None => sent.wrapping_add(1),
        };
        if self.suspended || in_flight < IN_FLIGHT || self.waiting >= PATIENCE {
            return true;
        }
        self.waiting += 1;
        false
    }

    /// A frame over the pipeline when it changed (or after a refresh) and the viewer keeps up:
    /// the changed tiles between StartFrame and EndFrame.
    pub(crate) fn frame(
        &mut self,
        pixels: &[u8],
        stride: usize,
        format: Format,
    ) -> Result<Vec<Vec<u8>>, FrameError> {
        let Some(surface) = self.surface else {
            return Ok(Vec::new());
        };
        let width = usize::from(self.width);
        let row = width * 4;
        let rows = usize::from(self.screen_height);
        let total = usize::from(self.height);
        if stride < row || pixels.len() < stride.saturating_mul(rows.saturating_sub(1)) + row {
            return Err(FrameError::Buffer);
        }
        let mut image = Vec::with_capacity(row * total);
        for r in 0..rows {
            image.extend_from_slice(
                pixels
                    .get(r * stride..r * stride + row)
                    .ok_or(FrameError::Buffer)?,
            );
        }
        // The surface's extra row (see `new`) goes out black.
        image.resize(row * total, 0);
        if image == self.last {
            return Ok(Vec::new());
        }
        let Some(id) = self.dvc.get_channel_id_by_type::<GraphicsPipelineServer>() else {
            return Ok(Vec::new());
        };
        if !self.may_send() {
            return Ok(Vec::new());
        }
        let edge = |v: usize| u16::try_from(v).map_err(|_| FrameError::Buffer);
        let frame_id = self.next_frame;
        self.clock = self.clock.wrapping_add(100);
        let ms = self.clock;
        // Hours, minutes, seconds and milliseconds of our clock (§2.2.1.3.1; the values fit).
        let timestamp = Timestamp {
            milliseconds: u16::try_from(ms % 1000).unwrap_or(0),
            seconds: u8::try_from(ms / 1000 % 60).unwrap_or(0),
            minutes: u8::try_from(ms / 60_000 % 60).unwrap_or(0),
            hours: u16::try_from(ms / 3_600_000 % 24).unwrap_or(0),
        };
        let mut pdus = vec![GfxPdu::StartFrame(StartFramePdu {
            timestamp,
            frame_id,
        })];
        for top in (0..total).step_by(GFX_TILE) {
            let th = GFX_TILE.min(total - top);
            for left in (0..width).step_by(GFX_TILE) {
                let tw = GFX_TILE.min(width - left);
                let mut tile = Vec::with_capacity(tw * th * 4);
                let mut changed = self.last.is_empty();
                for y in top..top + th {
                    let at = y * row + left * 4;
                    let part = image.get(at..at + tw * 4).ok_or(FrameError::Buffer)?;
                    changed = changed || self.last.get(at..at + tw * 4) != Some(part);
                    tile.extend_from_slice(part);
                }
                if !changed {
                    continue;
                }
                pdus.push(GfxPdu::WireToSurface1(WireToSurface1Pdu {
                    surface_id: surface,
                    codec_id: Codec1Type::Planar,
                    pixel_format: PixelFormat::ARgb,
                    destination_rectangle: ExclusiveRectangle {
                        left: edge(left)?,
                        top: edge(top)?,
                        right: edge(left + tw)?,
                        bottom: edge(top + th)?,
                    },
                    bitmap_data: planar(&tile, tw, th, format)?,
                }));
            }
        }
        pdus.push(GfxPdu::EndFrame(EndFramePdu { frame_id }));
        let mut messages: Vec<DvcMessage> = Vec::with_capacity(pdus.len());
        for pdu in pdus {
            let bytes = encode_vec(&pdu).map_err(|e| FrameError::Encode(e.to_string()))?;
            messages.push(Box::new(Wrapped(wrap_uncompressed(&bytes))));
        }
        let messages = encode_dvc_messages(id, messages, ChannelFlags::empty())
            .map_err(|e| FrameError::Encode(e.to_string()))?;
        let out = self
            .wire(messages)
            .map_err(|e| FrameError::Encode(format!("{e:?}")))?;
        self.next_frame = frame_id.wrapping_add(1);
        self.sent = Some(frame_id);
        self.last = image;
        Ok(out)
    }
}

/// One tile as an RDP 6.0 planar bitmap ([MS-RDPEGDI] §2.2.2.5.1): RLE where it is smaller
/// than the raw planes, the raw planes otherwise (RLE flag clear) – noise grows under RLE
/// beyond the buffer, which holds the header and three raw planes.
fn planar(tile: &[u8], width: usize, height: usize, format: Format) -> Result<Vec<u8>, FrameError> {
    let mut out = vec![0; width * height * 3 + 64];
    let encode = |rle: bool, out: &mut [u8]| {
        let mut encoder = BitmapStreamEncoder::new(width, height);
        let px = tile.as_chunks::<4>().0.iter().map(|p| p.as_slice());
        match format {
            Format::Bgrx => encoder.encode_pixels_stream::<_, BgrAChannels>(px, out, rle),
            Format::Rgbx => encoder.encode_pixels_stream::<_, RgbAChannels>(px, out, rle),
        }
    };
    let len = match encode(true, &mut out) {
        Ok(len) => len,
        Err(_) => encode(false, &mut out).map_err(|e| FrameError::Encode(e.to_string()))?,
    };
    out.truncate(len);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DVC Data PDU (§2.2.3.1) on `channel` carrying a Frame Acknowledge PDU (§2.2.2.13).
    fn ack(id: &[u8], cb: u8, cmd: u16, depth: u32, frame: u32) -> Vec<u8> {
        let mut b = vec![0x30 | cb];
        b.extend_from_slice(id);
        b.extend_from_slice(&cmd.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&20u32.to_le_bytes());
        b.extend_from_slice(&depth.to_le_bytes());
        b.extend_from_slice(&frame.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b
    }

    #[test]
    fn frame_acknowledgements_are_read_from_the_raw_channel_data() {
        assert_eq!(acknowledged(&ack(&[4], 0, 0x0D, 5, 9), 4), Some((9, 5)));
        assert_eq!(
            acknowledged(&ack(&[4, 1], 1, 0x0D, SUSPEND, 2), 0x104),
            Some((2, SUSPEND))
        );
        // Another channel, another PDU, a cut PDU, another DVC command: not ours.
        assert_eq!(acknowledged(&ack(&[5], 0, 0x0D, 0, 1), 4), None);
        assert_eq!(acknowledged(&ack(&[4], 0, 0x0C, 0, 1), 4), None);
        let cut = ack(&[4], 0, 0x0D, 0, 1);
        assert_eq!(acknowledged(cut.get(..12).unwrap(), 4), None);
        let mut create = ack(&[4], 0, 0x0D, 0, 1);
        create[0] = 0x10;
        assert_eq!(acknowledged(&create, 4), None);
        assert_eq!(acknowledged(&[], 4), None);
    }

    #[test]
    fn noise_falls_back_to_raw_planes_and_flat_tiles_shrink() {
        let mut seed = 0x1234_5678u32;
        let noise: Vec<u8> = (0..GFX_TILE * GFX_TILE * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                seed.to_le_bytes()[2]
            })
            .collect();
        let raw = planar(&noise, GFX_TILE, GFX_TILE, Format::Bgrx).unwrap();
        assert!(raw.len() >= GFX_TILE * GFX_TILE * 3);
        let flat = vec![0x40; GFX_TILE * GFX_TILE * 4];
        let small = planar(&flat, GFX_TILE, GFX_TILE, Format::Rgbx).unwrap();
        assert!(!small.is_empty() && small.len() < GFX_TILE * GFX_TILE);
    }

    #[test]
    fn a_screen_of_the_viewers_own_size_gets_one_more_row() {
        let gfx = Gfx::new(4, 1002, (200, 200), (200, 200));
        assert_eq!((gfx.width, gfx.height, gfx.screen_height), (200, 201, 200));
        let gfx = Gfx::new(4, 1002, (1280, 720), (200, 200));
        assert_eq!((gfx.width, gfx.height), (1280, 720));
    }

    #[test]
    fn frames_wait_for_acknowledgements_but_not_forever() {
        let mut gfx = Gfx::new(4, 1002, (64, 64), (200, 200));
        assert!(gfx.may_send());
        gfx.sent = Some(1);
        // Frames 0 and 1 are out and unacknowledged: held back up to PATIENCE times.
        for _ in 0..PATIENCE {
            assert!(!gfx.may_send());
        }
        assert!(gfx.may_send());
        gfx.on_ack(1, 0);
        assert!(gfx.may_send());
        // An old acknowledgement does not move back; a suspended viewer is never waited for.
        gfx.on_ack(0, 0);
        assert_eq!(gfx.acked, Some(1));
        gfx.sent = Some(4);
        assert!(!gfx.may_send());
        gfx.on_ack(2, SUSPEND);
        assert!(gfx.may_send());
    }
}
