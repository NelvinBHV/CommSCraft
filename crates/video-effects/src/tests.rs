use super::*;

/// A synthetic camera picture (I420): a grey background with fine stripes and, in the middle, a
/// bright "person" shape (head and shoulders) – enough to check the plumbing; the model's
/// quality itself is Google's (model card).
fn picture(w: usize, h: usize) -> Vec<u8> {
    let mut d = vec![0u8; w * h + 2 * (w / 2) * (h / 2)];
    for y in 0..h {
        for x in 0..w {
            let stripes = if (x / 4) % 2 == 0 { 60 } else { 140 };
            let (cx, cy) = (w as i64 / 2, h as i64 / 2);
            let (dx, dy) = (x as i64 - cx, y as i64 - cy);
            let head = dx * dx + (dy + h as i64 / 6).pow(2) < (h as i64 / 6).pow(2);
            let body = y as i64 > cy + h as i64 / 8 && dx.abs() < w as i64 / 5;
            d[y * w + x] = if head || body { 200 } else { stripes };
        }
    }
    for v in &mut d[w * h..] {
        *v = 128;
    }
    d
}

/// Off leaves the picture untouched and needs no model.
#[test]
fn off_changes_nothing() {
    let mut e = Effects::with(Effect::Off);
    let orig = picture(64, 48);
    let mut p = orig.clone();
    assert_eq!(e.apply(64, 48, &mut p), Ok(false));
    assert_eq!(p, orig);
    assert!(e.plan.is_none());
}

/// The bundled model loads and gives a mask of its size with values from 0 to 1.
#[test]
fn the_model_runs() {
    let mut e = Effects::with(Effect::Blur);
    let mut p = picture(640, 480);
    assert_eq!(e.apply(640, 480, &mut p), Ok(true));
    assert_eq!(e.mask.len(), MASK_W * MASK_H);
    assert!(e.mask.iter().all(|m| (0.0..=1.0).contains(m)));
}

/// Blurring with a mask that says "all background" removes the stripes; "all person" keeps them.
#[test]
fn blur_follows_the_mask() {
    let (w, h) = (320, 240);
    let orig = picture(w, h);
    let contrast = |d: &[u8]| {
        let row = &d[10 * w..10 * w + w];
        row.iter().max().unwrap() - row.iter().min().unwrap()
    };
    let mut back = orig.clone();
    blur_background(w as u32, h as u32, &mut back, &vec![0.0; MASK_W * MASK_H]);
    assert!(contrast(&back) < 20, "stripes blurred: {}", contrast(&back));
    let mut person = orig.clone();
    blur_background(w as u32, h as u32, &mut person, &vec![1.0; MASK_W * MASK_H]);
    assert_eq!(person, orig);
}

/// A replacement background covers the picture (aspect kept) and shows where the mask is 0.
#[test]
fn replacement_covers_the_background() {
    let bg = Background {
        width: 4,
        height: 2,
        // Left half red, right half blue.
        rgb: [[255, 0, 0], [255, 0, 0], [0, 0, 255], [0, 0, 255]]
            .iter()
            .cycle()
            .take(8)
            .flatten()
            .copied()
            .collect(),
    };
    let (w, h) = (64u32, 48u32);
    let i420 = i420_cover(&bg, w, h);
    assert_eq!(i420.len(), 64 * 48 + 2 * 32 * 24);
    // Red has a high V, blue a high U (BT.601).
    let (u0, v0) = (64 * 48, 64 * 48 + 32 * 24);
    assert!(i420[v0] > 200 && i420[u0] < 128, "left is red");
    assert!(i420[u0 + 31] > 200, "right is blue");
    let mut p = picture(64, 48);
    blend(w, h, &mut p, &i420, &vec![0.0; MASK_W * MASK_H]);
    assert_eq!(p, i420);
}

/// Pictures that are not I420 of a sane size are refused – with an effect on, the caller then
/// sends no camera picture.
#[test]
fn odd_pictures_are_refused() {
    let mut e = Effects::with(Effect::Blur);
    let mut short = vec![0u8; 100];
    assert_eq!(e.apply(64, 48, &mut short), Err(Error::Picture));
    let mut odd = vec![0u8; 63 * 48 * 2];
    assert_eq!(e.apply(63, 48, &mut odd), Err(Error::Picture));
}

/// A background image that is not an image, or missing, is an error, not a crash.
#[test]
fn bad_background_files() {
    let dir = std::env::temp_dir().join(format!("cc-effects-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("not-an-image.png");
    std::fs::write(&f, b"hello").unwrap();
    assert!(matches!(load_background(&f), Err(Error::Image(_))));
    assert!(matches!(
        load_background(&dir.join("missing.jpg")),
        Err(Error::Image(_))
    ));
    let png = dir.join("one.png");
    image::RgbImage::from_pixel(3, 2, image::Rgb([10, 20, 30]))
        .save(&png)
        .unwrap();
    let bg = load_background(&png).unwrap();
    assert_eq!((bg.width, bg.height, bg.rgb.len()), (3, 2, 18));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The effect settings are process-wide: the tests that change them run one after the other.
static SETTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The process-wide setting is followed by `new` effects.
#[test]
fn the_setting_is_followed() {
    let _g = SETTING.lock().unwrap_or_else(|e| e.into_inner());
    set_effect(Effect::Off);
    let mut e = Effects::new();
    let mut p = picture(64, 48);
    assert_eq!(e.apply(64, 48, &mut p), Ok(false));
    set_effect(Effect::Blur);
    assert_eq!(e.apply(64, 48, &mut p), Ok(true));
    set_effect(Effect::Off);
}

/// I-14: the preview shows the effect being chosen at once; calls keep the confirmed one.
#[test]
fn the_preview_shows_the_draft_and_calls_do_not() {
    let _g = SETTING.lock().unwrap_or_else(|e| e.into_inner());
    set_effect(Effect::Off);
    set_preview_effect(None);
    let mut call = Effects::new();
    let mut preview = Effects::for_preview();
    let mut p = picture(64, 48);
    set_preview_effect(Some(Effect::Blur));
    assert_eq!(call.apply(64, 48, &mut p), Ok(false));
    assert_eq!(preview.apply(64, 48, &mut p), Ok(true));
    // The options closed without OK: the preview goes back to the calls' effect.
    set_preview_effect(None);
    assert_eq!(preview.apply(64, 48, &mut p), Ok(false));
}

/// Time per camera picture with blur (segmentation and blending) on the CPU, for deciding
/// whether the GPU would pay (I-22). Run with `--ignored --nocapture` in a release build.
#[test]
#[ignore]
fn segmentation_speed() {
    for (w, h) in [(640u32, 480u32), (1280, 720)] {
        let mut e = Effects::with(Effect::Blur);
        let orig = picture(w as usize, h as usize);
        let mut p = orig.clone();
        assert_eq!(e.apply(w, h, &mut p), Ok(true));
        let n = 60;
        let start = std::time::Instant::now();
        for _ in 0..n {
            p.copy_from_slice(&orig);
            e.apply(w, h, &mut p).unwrap();
        }
        let per = start.elapsed() / n;
        let seg = std::time::Instant::now();
        for _ in 0..n {
            e.segment(w, h, &orig).unwrap();
        }
        eprintln!(
            "{w}×{h} blur: {per:?} per picture, segmentation alone {:?}",
            seg.elapsed() / n
        );
    }
}

/// The fast rounding gives the same bytes as rounding and clamping, also at the edges.
#[test]
fn bytes_round_as_before() {
    for v in [
        -3.0f32,
        -0.6,
        -0.5,
        -0.4,
        0.0,
        0.49,
        0.5,
        0.51,
        1.5,
        2.5,
        127.5,
        254.5,
        254.6,
        255.0,
        255.4,
        255.5,
        300.0,
        f32::NAN,
    ] {
        assert_eq!(to_byte(v), v.round().clamp(0.0, 255.0) as u8, "{v}");
    }
    for i in 0..=2_600_000u32 {
        let v = i as f32 / 10_000.0 - 1.0;
        assert_eq!(to_byte(v), v.round().clamp(0.0, 255.0) as u8, "{v}");
    }
}

/// #249 phase 2: the avatar fills the picture, the mouth follows the voice, the look survives
/// the settings, and the effect needs no camera picture (it replaces it whole).
#[test]
fn the_avatar_replaces_the_picture_and_talks() {
    use crate::avatar::{render, render_rgb, set_voice_level, voice_level, Look};
    let look = Look {
        skin: 2,
        hair: 1,
        style: 1,
        shirt: 0,
        backdrop: 0,
    };
    assert_eq!(Look::from_text(&look.to_text()), look);
    assert_eq!(
        Look::from_text("99,x"),
        Look {
            skin: 99 % 6,
            ..Look::default()
        }
    );
    let quiet = render(look, 640, 480, 0.0, 1000);
    let loud = render(look, 640, 480, 1.0, 1000);
    assert_eq!(quiet.len(), 640 * 480 * 3 / 2);
    assert_ne!(quiet, loud);
    // Silence keeps the mouth shut; speech opens it; muted it stays shut.
    set_voice_level(&[0; 320], false);
    assert!(voice_level() < 0.05);
    let speech: Vec<i16> = (0..320)
        .map(|i| if i % 2 == 0 { 8000 } else { -8000 })
        .collect();
    set_voice_level(&speech, false);
    assert!(voice_level() > 0.9);
    set_voice_level(&speech, true);
    assert_eq!(voice_level(), 0.0);
    let mut e = Effects::with(Effect::Avatar(look));
    let mut picture = vec![0u8; 640 * 480 * 3 / 2];
    assert_eq!(e.apply(640, 480, &mut picture), Ok(true));
    assert!(picture.iter().any(|b| *b != 0));
    // For looking at the drawing: COMMSCRAFT_AVATAR_PNG=file.png
    if let Some(path) = std::env::var_os("COMMSCRAFT_AVATAR_PNG") {
        let mut all = Vec::new();
        let looks = [
            look,
            Look {
                skin: 0,
                hair: 3,
                style: 0,
                shirt: 2,
                backdrop: 1,
            },
            Look {
                skin: 4,
                hair: 0,
                style: 2,
                shirt: 1,
                backdrop: 2,
            },
            Look {
                skin: 5,
                hair: 5,
                style: 3,
                shirt: 3,
                backdrop: 4,
            },
        ];
        for (i, l) in looks.iter().enumerate() {
            all.push(render_rgb(
                *l,
                320,
                240,
                if i % 2 == 0 { 0.0 } else { 0.8 },
                1000,
            ));
        }
        let mut img = image::RgbImage::new(640, 480);
        for (i, b) in all.iter().enumerate() {
            let (ox, oy) = ((i % 2) as u32 * 320, (i / 2) as u32 * 240);
            for y in 0..240u32 {
                for x in 0..320u32 {
                    let k = ((y * 320 + x) * 3) as usize;
                    let px = [b.rgb[k], b.rgb[k + 1], b.rgb[k + 2]];
                    img.put_pixel(ox + x, oy + y, image::Rgb(px));
                }
            }
        }
        img.save(path).unwrap();
    }
}

/// MCE-05: the framing finds the person and keeps the picture's aspect, zooms in at most 1.6
/// times and eases towards it; the light brightens a dark picture, never a bright one.
#[test]
fn framing_and_light_improve_the_picture() {
    use crate::improve::{apply_crop, brighten, crop_for, ease, gain_for, FULL};
    // No person: the whole picture.
    assert_eq!(crop_for(&vec![0.0; MASK_W * MASK_H]), FULL);
    // A person at the left: a crop around them, square in fractions (the aspect kept).
    let mut mask = vec![0.0f32; MASK_W * MASK_H];
    for y in 30..MASK_H {
        for x in 20..80 {
            mask[y * MASK_W + x] = 1.0;
        }
    }
    let c = crop_for(&mask);
    assert!((c[2] - c[0] - (c[3] - c[1])).abs() < 1e-4, "{c:?}");
    assert!(c[2] - c[0] >= 1.0 / 1.6 - 1e-4, "at most 1.6 times: {c:?}");
    assert!(c[0] < 0.2 && c[2] > 80.0 / MASK_W as f32, "{c:?}");
    let step = ease(FULL, c);
    assert!(step[2] < 1.0 && step[2] > c[2], "eased: {step:?}");
    // The crop scales up: a picture dark at the left and bright at the right shows more of the
    // left when cropped there.
    let (w, h) = (64u32, 48u32);
    let mut pic: Vec<u8> = (0..h)
        .flat_map(|_| (0..w).map(|x| if x < w / 2 { 40 } else { 200 }))
        .collect();
    pic.extend(std::iter::repeat_n(
        128u8,
        (w as usize / 2) * (h as usize / 2) * 2,
    ));
    let mut cropped = pic.clone();
    apply_crop(w, h, &mut cropped, [0.0, 0.0, 0.625, 0.625]);
    let dark = |p: &[u8]| {
        p.iter()
            .take((w * h) as usize)
            .filter(|v| **v < 100)
            .count()
    };
    assert!(dark(&cropped) > dark(&pic));
    // Light: a dark picture is brightened (bounded), a bright one is not.
    let mut dim = vec![50u8; (w * h) as usize];
    dim.extend(std::iter::repeat_n(
        128u8,
        (w as usize / 2) * (h as usize / 2) * 2,
    ));
    let g = gain_for(w, h, &dim, None);
    assert!(g > 1.5 && g <= 1.7, "{g}");
    brighten(w, h, &mut dim, g);
    assert!(dim[0] > 70 && dim[0] <= 235);
    assert_eq!(dim[(w * h) as usize], 128, "colour unchanged");
    let bright = vec![150u8; (w * h) as usize];
    assert_eq!(gain_for(w, h, &bright, None), 1.0);
}
