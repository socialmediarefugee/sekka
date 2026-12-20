//! Non-destructive PDF page appearance transforms: dark reading mode and
//! optional protan-type color-vision assistance (daltonization).
//!
//! All transformations operate strictly on rendered raster buffers at the
//! presentation layer. Underlying PDF files, embedded resources, text
//! extraction, and worker caches remain untouched.
//!
//! ## Dark mode
//!
//! Dark mode reverses perceptual lightness rather than performing naive
//! `255 - c` RGB inversion:
//!
//! 1. Decode sRGB components to linear RGB (IEC 61966-2-1).
//! 2. Compute Rec. 709 perceptual luminance `Y = 0.2126 R + 0.7152 G + 0.0722 B`.
//! 3. Convert `Y` to perceptual lightness `L_in` (sRGB OETF) and reverse it
//!    into the restricted reading range from [`DARK_BG`] (`#090B0E`) for white
//!    paper to [`DARK_FG`] (`#C8CCD2`) for black text.
//! 4. For neutral pixels (`R == G == B`, the vast majority of PDF text and
//!    paper), map directly along the cool slate ramp from `#090B0E` to
//!    `#C8CCD2`, preserving smooth antialiased stroke weight.
//! 5. For chromatic pixels, map to the target luminance `Y_out` while
//!    preserving hue (gamut-clamped and softly damped to 80% chroma so colored
//!    links, diagrams, and charts remain distinct without glowing harshly).
//!
//! Because this is a raster-level transformation over composited page tiles,
//! embedded photographs and illustrations also have their lightness reversed.
//!
//! ## Protan-type color-vision assistance
//!
//! Color-vision *simulation* and color-vision *assistance (daltonization)* are
//! distinct:
//!
//! - **Simulation** ([`simulate_protan_linear`]) models how an image appears to
//!   a viewer with protanomaly or protanopia using the physiologically-based
//!   linear-RGB matrices of Machado, Oliveira, and Fernandes (2009),
//!   *"A Physiologically-based Model for Simulation of Color Vision
//!   Deficiency"*, IEEE TVCG 15(6), 1291–1298.
//! - **Assistance / daltonization** ([`daltonize_protan_linear`]) computes the
//!   L-cone information lost under the Machado (2009) protan model and
//!   redistributes that error orthogonally into the intact S-cone (blue)
//!   channel while reinforcing residual M-cone (green) contrast (a
//!   luminance-preserving adaptation of Fidaner et al. 2005 error
//!   redistribution), scaled by a user-selectable [`ProtanAssist`] intensity.
//!   Neutral grays are invariant.

use std::sync::{Arc, LazyLock};

use aizome_kit::prelude::{Color, Image};
use serde::{Deserialize, Serialize};

/// Near-black dark-mode paper background (`#090B0E`).
pub const DARK_BG: [u8; 3] = [0x09, 0x0B, 0x0E];

/// Muted off-white dark-mode primary ink (`#C8CCD2`).
pub const DARK_FG: [u8; 3] = [0xC8, 0xCC, 0xD2];

/// Chroma damping applied to chromatic pixels in dark mode to keep saturated
/// colors comfortable against `#090B0E` while preserving hue distinctions.
const DARK_CHROMA_DAMP: f32 = 0.80;

/// Minimum pixel count worth fanning out across worker threads (256 KiB of
/// pixels, i.e. 1 MiB of RGBA).
const SPREAD_PIXELS: usize = 1 << 18;

/// Published Machado, Oliveira & Fernandes (2009) linear-sRGB simulation
/// matrix for moderate protanomaly (severity = 0.5).
const MACHADO_PROTAN_05: [[f32; 3]; 3] =
    [[0.458_064, 0.679_578, -0.137_642], [0.092_785, 0.846_313, 0.060_902], [-0.007_494, -0.016_807, 1.024_301]];

/// Published Machado, Oliveira & Fernandes (2009) linear-sRGB simulation
/// matrix for complete protanopia (severity = 1.0).
const MACHADO_PROTAN_10: [[f32; 3]; 3] =
    [[0.152_286, 1.052_583, -0.204_868], [0.114_503, 0.786_281, 0.099_216], [-0.003_882, -0.048_116, 1.051_998]];

/// Page appearance mode: unchanged original PDF rendering or dark reading mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageMode {
    #[default]
    Original,
    Dark,
}

/// Optional protan-type color-vision assistance (daltonization) intensity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtanAssist {
    #[default]
    Off,
    Mild,
    Moderate,
    Strong,
}

impl ProtanAssist {
    /// Correction intensity in `[0.0, 1.0]`.
    pub const fn intensity(self) -> f32 {
        match self {
            ProtanAssist::Off => 0.0,
            ProtanAssist::Mild => 0.40,
            ProtanAssist::Moderate => 0.70,
            ProtanAssist::Strong => 1.00,
        }
    }

    /// Correction strength as a whole percentage (`0`, `40`, `70`, `100`).
    pub const fn percent(self) -> u8 {
        match self {
            ProtanAssist::Off => 0,
            ProtanAssist::Mild => 40,
            ProtanAssist::Moderate => 70,
            ProtanAssist::Strong => 100,
        }
    }

    /// Discrete intensity step count in `0..=3` for visual level indicators.
    pub const fn steps(self) -> u8 {
        match self {
            ProtanAssist::Off => 0,
            ProtanAssist::Mild => 1,
            ProtanAssist::Moderate => 2,
            ProtanAssist::Strong => 3,
        }
    }

    /// Advance to the next intensity in `Off -> Mild -> Moderate -> Strong -> Off`.
    pub const fn next(self) -> ProtanAssist {
        match self {
            ProtanAssist::Off => ProtanAssist::Mild,
            ProtanAssist::Mild => ProtanAssist::Moderate,
            ProtanAssist::Moderate => ProtanAssist::Strong,
            ProtanAssist::Strong => ProtanAssist::Off,
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, ProtanAssist::Off)
    }

    pub const fn label(self) -> &'static str {
        match self {
            ProtanAssist::Off => "Off",
            ProtanAssist::Mild => "Mild",
            ProtanAssist::Moderate => "Moderate",
            ProtanAssist::Strong => "Strong",
        }
    }

    /// Active toolbar label (`Some("Protan 40%")`, etc.) when non-zero; `None` when `Off`.
    pub const fn toolbar_label(self) -> Option<&'static str> {
        match self {
            ProtanAssist::Off => None,
            ProtanAssist::Mild => Some("Protan 40%"),
            ProtanAssist::Moderate => Some("Protan 70%"),
            ProtanAssist::Strong => Some("Protan 100%"),
        }
    }
}

/// Effective display appearance applied to rendered PDF pages.
///
/// `mode` and `protan` are independently configurable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct PageAppearance {
    pub mode: PageMode,
    pub protan: ProtanAssist,
}

impl PageAppearance {
    pub const ORIGINAL: PageAppearance = PageAppearance { mode: PageMode::Original, protan: ProtanAssist::Off };
    pub const DARK: PageAppearance = PageAppearance { mode: PageMode::Dark, protan: ProtanAssist::Off };

    /// True when neither dark appearance nor protan assistance is active.
    pub const fn is_original(self) -> bool {
        matches!(self.mode, PageMode::Original) && matches!(self.protan, ProtanAssist::Off)
    }

    pub const fn is_dark(self) -> bool {
        matches!(self.mode, PageMode::Dark)
    }

    /// The page paper color used for blank tiles and uncovered stand-in areas.
    pub const fn paper_color(self) -> Color {
        match self.mode {
            PageMode::Original => Color::WHITE,
            PageMode::Dark => Color::rgb8(DARK_BG[0], DARK_BG[1], DARK_BG[2]),
        }
    }

    /// Opaque RGBA pixel representing bare page paper under this appearance.
    pub const fn paper_pixel(self) -> [u8; 4] {
        match self.mode {
            PageMode::Original => [255, 255, 255, 255],
            PageMode::Dark => [DARK_BG[0], DARK_BG[1], DARK_BG[2], 255],
        }
    }

    /// Transform a single straight (non-premultiplied) RGBA pixel.
    ///
    /// Fully transparent pixels (`a == 0`) remain `[0, 0, 0, 0]`; partially
    /// transparent pixels transform their RGB channels and preserve `a`.
    #[inline]
    pub fn transform_rgba_pixel(self, rgba: [u8; 4]) -> [u8; 4] {
        if self.is_original() {
            return rgba;
        }
        let a = rgba[3];
        if a == 0 {
            return [0, 0, 0, 0];
        }
        let rgb = transform_rgb([rgba[0], rgba[1], rgba[2]], self, &TABLES);
        [rgb[0], rgb[1], rgb[2], a]
    }

    /// Transform a single premultiplied RGBA pixel.
    ///
    /// Opaque pixels (`a == 255`, the common case for PDF tiles) take the
    /// direct fast path with no unpremultiply/re-premultiply division.
    #[inline]
    pub fn transform_premultiplied_pixel(self, rgba: [u8; 4]) -> [u8; 4] {
        if self.is_original() {
            return rgba;
        }
        let a = rgba[3];
        if a == 255 {
            let rgb = transform_rgb([rgba[0], rgba[1], rgba[2]], self, &TABLES);
            return [rgb[0], rgb[1], rgb[2], 255];
        }
        if a == 0 {
            return [0, 0, 0, 0];
        }
        let a32 = u32::from(a);
        let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
        let straight = [unpre(rgba[0]), unpre(rgba[1]), unpre(rgba[2])];
        let rgb = transform_rgb(straight, self, &TABLES);
        let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
        [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a]
    }

    /// Transform a buffer of premultiplied RGBA pixels in place on the current
    /// thread (used inside already-parallelized workers such as `standin`).
    pub(crate) fn transform_premultiplied_in_place_serial(self, px: &mut [u8]) {
        if self.is_original() {
            return;
        }
        transform_chunk_premultiplied(px.as_chunks_mut::<4>().0, self, &TABLES);
    }

    /// Return a presentation `Image` for `img` on the current thread without
    /// spawning nested worker threads (used inside already-parallelized batches).
    pub(crate) fn transform_image_serial(self, img: &Image) -> Image {
        if self.is_original() {
            return img.clone();
        }
        let Some(src) = img.premultiplied_pixels() else {
            return img.clone();
        };
        let (w, h) = img.pixel_size();
        let mut out: Arc<[u8]> = std::iter::repeat_n(0u8, src.len()).collect();
        if let Some(dst) = Arc::get_mut(&mut out) {
            transform_slice_premultiplied(src.as_chunks::<4>().0, dst.as_chunks_mut::<4>().0, self, &TABLES);
        }
        Image::from_premultiplied_rgba(w, h, out)
            .map(|transformed| transformed.with_scale(img.scale()))
            .unwrap_or_else(|| img.clone())
    }

    /// Transform a buffer of premultiplied RGBA pixels in place.
    pub fn transform_premultiplied_in_place(self, px: &mut [u8]) {
        if self.is_original() {
            return;
        }
        let tables = &*TABLES;
        let pixels = px.as_chunks_mut::<4>().0;
        let threads = worker_threads(pixels.len());
        if threads <= 1 {
            transform_chunk_premultiplied(pixels, self, tables);
        } else {
            let per = pixels.len().div_ceil(threads);
            std::thread::scope(|scope| {
                for chunk in pixels.chunks_mut(per) {
                    scope.spawn(move || transform_chunk_premultiplied(chunk, self, tables));
                }
            });
        }
    }

    /// Transform a buffer of premultiplied RGBA pixels into a newly allocated
    /// `Arc<[u8]>`, parallelizing across worker threads for large tiles.
    pub fn transform_premultiplied_rgba(self, src: &[u8]) -> Arc<[u8]> {
        let mut out: Arc<[u8]> = std::iter::repeat_n(0u8, src.len()).collect();
        if let Some(dst) = Arc::get_mut(&mut out) {
            if self.is_original() {
                dst.copy_from_slice(src);
                return out;
            }
            let tables = &*TABLES;
            let src_px = src.as_chunks::<4>().0;
            let dst_px = dst.as_chunks_mut::<4>().0;
            let threads = worker_threads(src_px.len());
            if threads <= 1 {
                transform_slice_premultiplied(src_px, dst_px, self, tables);
            } else {
                let per = src_px.len().div_ceil(threads);
                std::thread::scope(|scope| {
                    for (s, d) in src_px.chunks(per).zip(dst_px.chunks_mut(per)) {
                        scope.spawn(move || transform_slice_premultiplied(s, d, self, tables));
                    }
                });
            }
        }
        out
    }

    /// Return a presentation `Image` for `img` under this appearance.
    ///
    /// In [`PageAppearance::ORIGINAL`], clones the `Image` handle with zero
    /// pixel work or allocation.
    pub fn transform_image(self, img: &Image) -> Image {
        if self.is_original() {
            return img.clone();
        }
        let Some(src) = img.premultiplied_pixels() else {
            return img.clone();
        };
        let (w, h) = img.pixel_size();
        let px = self.transform_premultiplied_rgba(src);
        Image::from_premultiplied_rgba(w, h, px)
            .map(|transformed| transformed.with_scale(img.scale()))
            .unwrap_or_else(|| img.clone())
    }
}

/// Precomputed lookup tables avoiding `powf` in the pixel hot loop.
struct Tables {
    srgb_to_lin: [f32; 256],
    lin_to_srgb: [u8; 4096],
    /// Direct neutral-gray dark-mode sRGB output for `R == G == B == v`.
    dark_gray: [[u8; 3]; 256],
    /// Linear-RGB neutral target `(BG..FG)` indexed by `L_in` in `0..1024`.
    dark_base_lin: [[f32; 3]; 1024],
    /// Protan-shifted neutral-gray table (for Dark + Protan neutral pixels;
    /// note `#090B0E..#C8CCD2` has a subtle cool tint whose R/B delta is tiny,
    /// so we run it through daltonize once at table init).
    dark_gray_protan: [[[u8; 3]; 256]; 3],
}

static TABLES: LazyLock<Tables> = LazyLock::new(Tables::build);

impl Tables {
    fn build() -> Tables {
        let mut srgb_to_lin = [0.0f32; 256];
        for (i, slot) in srgb_to_lin.iter_mut().enumerate() {
            *slot = srgb_to_linear_exact(i as f32 / 255.0);
        }
        let mut lin_to_srgb = [0u8; 4096];
        for (i, slot) in lin_to_srgb.iter_mut().enumerate() {
            *slot = (linear_to_srgb_exact(i as f32 / 4095.0) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        let mut dark_gray = [[0u8; 3]; 256];
        for (v, slot) in dark_gray.iter_mut().enumerate() {
            let t = 1.0 - v as f32 / 255.0;
            *slot = [
                (DARK_BG[0] as f32 + (DARK_FG[0] as f32 - DARK_BG[0] as f32) * t).round() as u8,
                (DARK_BG[1] as f32 + (DARK_FG[1] as f32 - DARK_BG[1] as f32) * t).round() as u8,
                (DARK_BG[2] as f32 + (DARK_FG[2] as f32 - DARK_BG[2] as f32) * t).round() as u8,
            ];
        }
        let mut dark_base_lin = [[0.0f32; 3]; 1024];
        for (i, slot) in dark_base_lin.iter_mut().enumerate() {
            let t = 1.0 - i as f32 / 1023.0;
            let sr = (DARK_BG[0] as f32 + (DARK_FG[0] as f32 - DARK_BG[0] as f32) * t) / 255.0;
            let sg = (DARK_BG[1] as f32 + (DARK_FG[1] as f32 - DARK_BG[1] as f32) * t) / 255.0;
            let sb = (DARK_BG[2] as f32 + (DARK_FG[2] as f32 - DARK_BG[2] as f32) * t) / 255.0;
            *slot = [srgb_to_linear_exact(sr), srgb_to_linear_exact(sg), srgb_to_linear_exact(sb)];
        }
        let mut dark_gray_protan = [[[0u8; 3]; 256]; 3];
        for (k, assist) in [ProtanAssist::Mild, ProtanAssist::Moderate, ProtanAssist::Strong].into_iter().enumerate() {
            let intensity = assist.intensity();
            for v in 0..256 {
                let g = dark_gray[v];
                let lin = [srgb_to_lin[g[0] as usize], srgb_to_lin[g[1] as usize], srgb_to_lin[g[2] as usize]];
                let out = daltonize_protan_linear(lin, intensity);
                dark_gray_protan[k][v] = [
                    lin_to_srgb[(out[0].clamp(0.0, 1.0) * 4095.0 + 0.5) as usize],
                    lin_to_srgb[(out[1].clamp(0.0, 1.0) * 4095.0 + 0.5) as usize],
                    lin_to_srgb[(out[2].clamp(0.0, 1.0) * 4095.0 + 0.5) as usize],
                ];
            }
        }
        Tables { srgb_to_lin, lin_to_srgb, dark_gray, dark_base_lin, dark_gray_protan }
    }

    #[inline]
    fn lin_to_u8(&self, v: f32) -> u8 {
        self.lin_to_srgb[(v.clamp(0.0, 1.0) * 4095.0 + 0.5) as usize]
    }
}

/// IEC 61966-2-1 sRGB EOTF (sRGB `[0, 1]` -> linear RGB `[0, 1]`).
#[inline]
pub fn srgb_to_linear_exact(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// IEC 61966-2-1 sRGB OETF (linear RGB `[0, 1]` -> sRGB `[0, 1]`).
#[inline]
pub fn linear_to_srgb_exact(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Rec. 709 perceptual luminance of a linear RGB color.
#[inline]
pub fn linear_luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Simulate protan-type color-vision deficiency in linear RGB using the
/// physiologically-based model of Machado, Oliveira & Fernandes (2009).
///
/// `severity` is clamped to `[0.0, 1.0]`: `0.0` is normal trichromacy, `0.5`
/// is moderate protanomaly, and `1.0` is complete protanopia.
///
/// Note: this is a **simulation** model for engineering evaluation and error
/// computation, *not* a correction filter.
pub fn simulate_protan_linear(rgb: [f32; 3], severity: f32) -> [f32; 3] {
    let s = severity.clamp(0.0, 1.0);
    if s <= 0.0 {
        return rgb;
    }
    let m = if s >= 1.0 {
        MACHADO_PROTAN_10
    } else if s <= 0.5 {
        let t = s * 2.0;
        lerp_mat(IDENTITY, MACHADO_PROTAN_05, t)
    } else {
        let t = (s - 0.5) * 2.0;
        lerp_mat(MACHADO_PROTAN_05, MACHADO_PROTAN_10, t)
    };
    mul_mat(m, rgb)
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[inline]
fn lerp_mat(a: [[f32; 3]; 3], b: [[f32; 3]; 3], t: f32) -> [[f32; 3]; 3] {
    let u = 1.0 - t;
    [
        [a[0][0] * u + b[0][0] * t, a[0][1] * u + b[0][1] * t, a[0][2] * u + b[0][2] * t],
        [a[1][0] * u + b[1][0] * t, a[1][1] * u + b[1][1] * t, a[1][2] * u + b[1][2] * t],
        [a[2][0] * u + b[2][0] * t, a[2][1] * u + b[2][1] * t, a[2][2] * u + b[2][2] * t],
    ]
}

#[inline]
fn mul_mat(m: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Apply protan-type daltonization in linear RGB: estimate the L-cone signal
/// lost under Machado (2009) protan simulation and redistribute it into the
/// M and S channels (Fidaner et al. 2005 error matrix), scaled by `intensity`.
///
/// Neutral grays (`r == g == b`) produce zero error and remain invariant.
#[inline]
pub fn daltonize_protan_linear(rgb: [f32; 3], intensity: f32) -> [f32; 3] {
    let alpha = intensity.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return rgb;
    }
    let sim = mul_mat(MACHADO_PROTAN_10, rgb);
    let sr = sim[0].clamp(0.0, 1.0);
    let sg = sim[1].clamp(0.0, 1.0);
    let sb = sim[2].clamp(0.0, 1.0);
    let er = rgb[0] - sr;
    let eg = rgb[1] - sg;
    let eb = rgb[2] - sb;
    // Balanced protan error redistribution (Machado 2009 error model +
    // Fidaner-style redistribution tuned to separate red/green along the
    // intact S-cone (blue-yellow) axis while adding moderate M-cone lift so
    // corrected reds do not collapse onto saturated blues):
    //   [ 0.00, 0.00, 0.00 ]
    //   [ 0.35, 0.50, 0.00 ]
    //   [ 0.50, 0.00, 1.00 ]
    let dg = 0.35 * er + 0.5 * eg;
    let db = 0.50 * er + eb;
    [rgb[0].clamp(0.0, 1.0), (rgb[1] + alpha * dg).clamp(0.0, 1.0), (rgb[2] + alpha * db).clamp(0.0, 1.0)]
}

#[inline]
fn dark_linear(rgb: [f32; 3], tables: &Tables) -> [f32; 3] {
    let y_in = linear_luminance(rgb).clamp(0.0, 1.0);
    // Approximate L_in = linear_to_srgb(y_in) via the 4096-entry LUT (0..255),
    // mapped into the 1024-entry dark_base_lin ramp.
    let l_u8 = tables.lin_to_u8(y_in);
    let base = tables.dark_base_lin[((u32::from(l_u8) * 1023 + 127) / 255) as usize];
    let dr = rgb[0] - y_in;
    let dg = rgb[1] - y_in;
    let db = rgb[2] - y_in;
    // Scale the chromatic residual so every channel stays in [0, 1] while
    // preserving exact target luminance (0.2126*dr + 0.7152*dg + 0.0722*db = 0).
    let mut k = 1.0f32;
    for (b, d) in [(base[0], dr), (base[1], dg), (base[2], db)] {
        if d > 1e-6 {
            k = k.min((1.0 - b) / d);
        } else if d < -1e-6 {
            k = k.min(-b / d);
        }
    }
    let k = k.clamp(0.0, 1.0) * DARK_CHROMA_DAMP;
    [(base[0] + k * dr).clamp(0.0, 1.0), (base[1] + k * dg).clamp(0.0, 1.0), (base[2] + k * db).clamp(0.0, 1.0)]
}

#[inline]
fn transform_rgb(rgb: [u8; 3], appearance: PageAppearance, tables: &Tables) -> [u8; 3] {
    let neutral = rgb[0] == rgb[1] && rgb[1] == rgb[2];
    match (appearance.mode, appearance.protan) {
        (PageMode::Original, ProtanAssist::Off) => rgb,
        (PageMode::Dark, ProtanAssist::Off) => {
            if neutral {
                return tables.dark_gray[rgb[0] as usize];
            }
            let lin = [
                tables.srgb_to_lin[rgb[0] as usize],
                tables.srgb_to_lin[rgb[1] as usize],
                tables.srgb_to_lin[rgb[2] as usize],
            ];
            let out = dark_linear(lin, tables);
            [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
        }
        (PageMode::Original, assist) => {
            if neutral {
                return rgb;
            }
            let lin = [
                tables.srgb_to_lin[rgb[0] as usize],
                tables.srgb_to_lin[rgb[1] as usize],
                tables.srgb_to_lin[rgb[2] as usize],
            ];
            let out = daltonize_protan_linear(lin, assist.intensity());
            [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
        }
        (PageMode::Dark, assist) => {
            if neutral {
                let idx = match assist {
                    ProtanAssist::Mild => 0,
                    ProtanAssist::Moderate => 1,
                    ProtanAssist::Strong => 2,
                    ProtanAssist::Off => return tables.dark_gray[rgb[0] as usize],
                };
                return tables.dark_gray_protan[idx][rgb[0] as usize];
            }
            let lin = [
                tables.srgb_to_lin[rgb[0] as usize],
                tables.srgb_to_lin[rgb[1] as usize],
                tables.srgb_to_lin[rgb[2] as usize],
            ];
            let dark = dark_linear(lin, tables);
            let out = daltonize_protan_linear(dark, assist.intensity());
            [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
        }
    }
}

fn transform_chunk_premultiplied(pixels: &mut [[u8; 4]], appearance: PageAppearance, tables: &Tables) {
    match (appearance.mode, appearance.protan) {
        (PageMode::Original, ProtanAssist::Off) => {}
        (PageMode::Dark, ProtanAssist::Off) => {
            let dark_gray = &tables.dark_gray;
            for p in pixels {
                let a = p[3];
                if a == 255 {
                    let (r, g, b) = (p[0], p[1], p[2]);
                    let rgb = if r == g && g == b {
                        dark_gray[r as usize]
                    } else {
                        let lin = [
                            tables.srgb_to_lin[r as usize],
                            tables.srgb_to_lin[g as usize],
                            tables.srgb_to_lin[b as usize],
                        ];
                        let out = dark_linear(lin, tables);
                        [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
                    };
                    p[0] = rgb[0];
                    p[1] = rgb[1];
                    p[2] = rgb[2];
                } else if a == 0 {
                    *p = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(p[0]), unpre(p[1]), unpre(p[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *p = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
        (PageMode::Original, assist) => {
            let intensity = assist.intensity();
            for p in pixels {
                let a = p[3];
                if a == 255 {
                    let (r, g, b) = (p[0], p[1], p[2]);
                    if r == g && g == b {
                        continue;
                    }
                    let lin = [
                        tables.srgb_to_lin[r as usize],
                        tables.srgb_to_lin[g as usize],
                        tables.srgb_to_lin[b as usize],
                    ];
                    let out = daltonize_protan_linear(lin, intensity);
                    p[0] = tables.lin_to_u8(out[0]);
                    p[1] = tables.lin_to_u8(out[1]);
                    p[2] = tables.lin_to_u8(out[2]);
                } else if a == 0 {
                    *p = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(p[0]), unpre(p[1]), unpre(p[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *p = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
        (PageMode::Dark, assist) => {
            let intensity = assist.intensity();
            let idx = match assist {
                ProtanAssist::Mild => 0,
                ProtanAssist::Moderate => 1,
                ProtanAssist::Strong => 2,
                ProtanAssist::Off => unreachable!(),
            };
            let gray_lut = &tables.dark_gray_protan[idx];
            for p in pixels {
                let a = p[3];
                if a == 255 {
                    let (r, g, b) = (p[0], p[1], p[2]);
                    let rgb = if r == g && g == b {
                        gray_lut[r as usize]
                    } else {
                        let lin = [
                            tables.srgb_to_lin[r as usize],
                            tables.srgb_to_lin[g as usize],
                            tables.srgb_to_lin[b as usize],
                        ];
                        let out = daltonize_protan_linear(dark_linear(lin, tables), intensity);
                        [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
                    };
                    p[0] = rgb[0];
                    p[1] = rgb[1];
                    p[2] = rgb[2];
                } else if a == 0 {
                    *p = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(p[0]), unpre(p[1]), unpre(p[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *p = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
    }
}

fn transform_slice_premultiplied(src: &[[u8; 4]], dst: &mut [[u8; 4]], appearance: PageAppearance, tables: &Tables) {
    match (appearance.mode, appearance.protan) {
        (PageMode::Original, ProtanAssist::Off) => dst.copy_from_slice(src),
        (PageMode::Dark, ProtanAssist::Off) => {
            let dark_gray = &tables.dark_gray;
            for (s, d) in src.iter().zip(dst.iter_mut()) {
                let a = s[3];
                if a == 255 {
                    let (r, g, b) = (s[0], s[1], s[2]);
                    let rgb = if r == g && g == b {
                        dark_gray[r as usize]
                    } else {
                        let lin = [
                            tables.srgb_to_lin[r as usize],
                            tables.srgb_to_lin[g as usize],
                            tables.srgb_to_lin[b as usize],
                        ];
                        let out = dark_linear(lin, tables);
                        [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
                    };
                    *d = [rgb[0], rgb[1], rgb[2], 255];
                } else if a == 0 {
                    *d = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(s[0]), unpre(s[1]), unpre(s[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *d = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
        (PageMode::Original, assist) => {
            let intensity = assist.intensity();
            for (s, d) in src.iter().zip(dst.iter_mut()) {
                let a = s[3];
                if a == 255 {
                    let (r, g, b) = (s[0], s[1], s[2]);
                    if r == g && g == b {
                        *d = *s;
                    } else {
                        let lin = [
                            tables.srgb_to_lin[r as usize],
                            tables.srgb_to_lin[g as usize],
                            tables.srgb_to_lin[b as usize],
                        ];
                        let out = daltonize_protan_linear(lin, intensity);
                        *d = [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2]), 255];
                    }
                } else if a == 0 {
                    *d = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(s[0]), unpre(s[1]), unpre(s[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *d = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
        (PageMode::Dark, assist) => {
            let intensity = assist.intensity();
            let idx = match assist {
                ProtanAssist::Mild => 0,
                ProtanAssist::Moderate => 1,
                ProtanAssist::Strong => 2,
                ProtanAssist::Off => unreachable!(),
            };
            let gray_lut = &tables.dark_gray_protan[idx];
            for (s, d) in src.iter().zip(dst.iter_mut()) {
                let a = s[3];
                if a == 255 {
                    let (r, g, b) = (s[0], s[1], s[2]);
                    let rgb = if r == g && g == b {
                        gray_lut[r as usize]
                    } else {
                        let lin = [
                            tables.srgb_to_lin[r as usize],
                            tables.srgb_to_lin[g as usize],
                            tables.srgb_to_lin[b as usize],
                        ];
                        let out = daltonize_protan_linear(dark_linear(lin, tables), intensity);
                        [tables.lin_to_u8(out[0]), tables.lin_to_u8(out[1]), tables.lin_to_u8(out[2])]
                    };
                    *d = [rgb[0], rgb[1], rgb[2], 255];
                } else if a == 0 {
                    *d = [0, 0, 0, 0];
                } else {
                    let a32 = u32::from(a);
                    let unpre = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
                    let rgb = transform_rgb([unpre(s[0]), unpre(s[1]), unpre(s[2])], appearance, tables);
                    let repre = |c: u8| ((u32::from(c) * a32 + 127) / 255) as u8;
                    *d = [repre(rgb[0]), repre(rgb[1]), repre(rgb[2]), a];
                }
            }
        }
    }
}

fn worker_threads(pixels: usize) -> usize {
    if pixels < SPREAD_PIXELS {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1).clamp(1, 16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(px: [u8; 4]) -> f32 {
        linear_luminance([
            srgb_to_linear_exact(f32::from(px[0]) / 255.0),
            srgb_to_linear_exact(f32::from(px[1]) / 255.0),
            srgb_to_linear_exact(f32::from(px[2]) / 255.0),
        ])
    }

    fn rgb_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let dr = a[0] - b[0];
        let dg = a[1] - b[1];
        let db = a[2] - b[2];
        (dr * dr + dg * dg + db * db).sqrt()
    }

    #[test]
    fn original_mode_is_exact_identity() {
        let samples = [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [128, 128, 128, 255],
            [220, 40, 30, 255],
            [40, 160, 50, 128],
            [0, 0, 0, 0],
        ];
        for px in samples {
            assert_eq!(PageAppearance::ORIGINAL.transform_rgba_pixel(px), px);
            assert_eq!(PageAppearance::ORIGINAL.transform_premultiplied_pixel(px), px);
        }
    }

    #[test]
    fn dark_mode_maps_grayscale_and_alpha_correctly() {
        let dark = PageAppearance::DARK;
        // White -> near-black (#090B0E).
        let white = dark.transform_rgba_pixel([255, 255, 255, 255]);
        assert_eq!(white, [DARK_BG[0], DARK_BG[1], DARK_BG[2], 255]);
        // Black -> muted light gray (#C8CCD2), not harsh pure white.
        let black = dark.transform_rgba_pixel([0, 0, 0, 255]);
        assert_eq!(black, [DARK_FG[0], DARK_FG[1], DARK_FG[2], 255]);
        assert!(black[0] < 230 && black[1] < 230 && black[2] < 230);
        // Mid-gray -> intermediate gray strictly between background and text.
        let mid = dark.transform_rgba_pixel([128, 128, 128, 255]);
        assert!(mid[1] > 80 && mid[1] < 140, "mid-gray mapped to {mid:?}");
        // Light gray -> darkened gray.
        let light = dark.transform_rgba_pixel([192, 192, 192, 255]);
        assert!(light[1] < 192 && light[1] > white[1] + 20 && light[1] < mid[1], "light gray: {light:?}");
        // Dark gray -> lightened gray.
        let dark_gray = dark.transform_rgba_pixel([64, 64, 64, 255]);
        assert!(dark_gray[1] > 64 && dark_gray[1] > mid[1] && dark_gray[1] < black[1], "dark gray: {dark_gray:?}");
        // Transparent pixel stays transparent.
        assert_eq!(dark.transform_rgba_pixel([200, 100, 50, 0]), [0, 0, 0, 0]);
        assert_eq!(dark.transform_premultiplied_pixel([0, 0, 0, 0]), [0, 0, 0, 0]);
        // Semi-transparent pixel preserves alpha and transforms premultiplied channels cleanly.
        let semi_straight = dark.transform_rgba_pixel([0, 0, 0, 128]);
        assert_eq!(semi_straight, [DARK_FG[0], DARK_FG[1], DARK_FG[2], 128]);
        let semi_pre = dark.transform_premultiplied_pixel([0, 0, 0, 128]);
        assert_eq!(semi_pre[3], 128);
        assert!((i32::from(semi_pre[0]) - 100).abs() <= 2, "{semi_pre:?}");
    }

    #[test]
    fn dark_mode_preserves_antialiased_edge_smoothness() {
        let dark = PageAppearance::DARK;
        // Simulated antialiased edge of black text on white background:
        // monotonically decreasing input luminance must produce monotonically
        // increasing output luminance with smooth steps (no sudden jumps).
        let ramp: Vec<[u8; 4]> = (0..=255).rev().map(|v| dark.transform_rgba_pixel([v, v, v, 255])).collect();
        for pair in ramp.windows(2) {
            assert!(pair[1][0] >= pair[0][0] && pair[1][1] >= pair[0][1] && pair[1][2] >= pair[0][2]);
            assert!(pair[1][0] - pair[0][0] <= 2, "step jump: {pair:?}");
        }
        // 50% coverage edge (128) sits near the perceptual midpoint of BG and FG.
        let edge = dark.transform_rgba_pixel([128, 128, 128, 255]);
        let expected_mid = (i32::from(DARK_BG[1]) + i32::from(DARK_FG[1])) / 2;
        assert!((i32::from(edge[1]) - expected_mid).abs() <= 2, "{edge:?} vs {expected_mid}");
    }

    #[test]
    fn dark_mode_preserves_hue_identity_for_colored_inputs() {
        let dark = PageAppearance::DARK;
        let red = dark.transform_rgba_pixel([180, 20, 20, 255]);
        let green = dark.transform_rgba_pixel([20, 140, 20, 255]);
        let blue = dark.transform_rgba_pixel([20, 40, 200, 255]);
        // Each primary retains its dominant channel (color information is preserved,
        // not discarded to monochrome, while luminance is inverted).
        assert!(red[0] > red[1] && red[0] > red[2], "red lost hue: {red:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "green lost hue: {green:?}");
        assert!(blue[2] > blue[0] && blue[2] > blue[1], "blue lost hue: {blue:?}");
        // Dark ink colors become significantly brighter than the dark background.
        let bg_y = luma([DARK_BG[0], DARK_BG[1], DARK_BG[2], 255]);
        for (name, c) in [("red", red), ("green", green), ("blue", blue)] {
            assert!(luma(c) > bg_y + 0.12, "{name} too dark on dark paper: {c:?}");
        }
    }

    #[test]
    fn transform_is_deterministic_across_single_and_multi_thread() {
        // Large enough to trigger multi-threaded processing (>= SPREAD_PIXELS).
        let w = 600u32;
        let h = 500u32;
        let mut src = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 7 + y * 3) % 256) as u8;
                let g = ((x * 5 + y * 11) % 256) as u8;
                let b = ((x * 13 + y * 2) % 256) as u8;
                src.extend_from_slice(&[r, g, b, 255]);
            }
        }
        for app in [
            PageAppearance::DARK,
            PageAppearance { mode: PageMode::Original, protan: ProtanAssist::Strong },
            PageAppearance { mode: PageMode::Dark, protan: ProtanAssist::Moderate },
        ] {
            let a = app.transform_premultiplied_rgba(&src);
            let b = app.transform_premultiplied_rgba(&src);
            assert_eq!(&a[..], &b[..], "non-deterministic for {app:?}");
            let mut in_place = src.clone();
            app.transform_premultiplied_in_place(&mut in_place);
            assert_eq!(&a[..], &in_place[..], "in-place diverged for {app:?}");
        }
    }

    #[test]
    fn protan_assist_separates_red_green_confusion_pairs_and_preserves_neutrals() {
        // Neutrals are invariant under protan assistance on original paper.
        for v in [0u8, 64, 128, 192, 255] {
            let px = [v, v, v, 255];
            let app = PageAppearance { mode: PageMode::Original, protan: ProtanAssist::Strong };
            assert_eq!(app.transform_rgba_pixel(px), px, "neutral {v} altered");
        }
        // Iso-luminant / low-luminance-contrast red vs green pair (classic protan
        // confusion pair in charts and maps).
        let pairs: [([f32; 3], [f32; 3], &str); 3] = [
            ([0.80, 0.10, 0.10], [0.10, 0.30, 0.10], "iso-luminant red vs dark green"),
            ([0.90, 0.15, 0.10], [0.25, 0.45, 0.10], "chart crimson vs olive green"),
            ([0.60, 0.05, 0.05], [0.05, 0.20, 0.05], "low-luminance red vs forest green"),
        ];
        for (red, green, label) in pairs {
            for severity in [0.5f32, 1.0] {
                let raw_r = simulate_protan_linear(red, severity);
                let raw_g = simulate_protan_linear(green, severity);
                let raw_dist = rgb_distance(raw_r, raw_g);
                let raw_by = (raw_r[2] - raw_g[2]).abs();
                let mut prev_by = raw_by;
                let mut strong_dist = raw_dist;
                for assist in [ProtanAssist::Mild, ProtanAssist::Moderate, ProtanAssist::Strong] {
                    let c_red = daltonize_protan_linear(red, assist.intensity());
                    let c_green = daltonize_protan_linear(green, assist.intensity());
                    let sim_r = simulate_protan_linear(c_red, severity);
                    let sim_g = simulate_protan_linear(c_green, severity);
                    let corr_by = (sim_r[2] - sim_g[2]).abs();
                    assert!(
                        corr_by > prev_by + 0.05,
                        "{label} (sev={severity}, {assist:?}): blue-yellow separation should grow monotonically ({prev_by} -> {corr_by})"
                    );
                    prev_by = corr_by;
                    strong_dist = rgb_distance(sim_r, sim_g);
                }
                assert!(
                    strong_dist > raw_dist * 1.5,
                    "{label} (sev={severity}): strong assist should substantially improve separation ({raw_dist} -> {strong_dist})"
                );
            }
        }
        // Verify other meaningful distinctions (blue vs yellow, blue vs red)
        // are not collapsed by strong protan daltonization.
        let blue = [0.08, 0.15, 0.85];
        let yellow = [0.90, 0.85, 0.08];
        let red = [0.85, 0.10, 0.10];
        let c_blue = daltonize_protan_linear(blue, ProtanAssist::Strong.intensity());
        let c_yellow = daltonize_protan_linear(yellow, ProtanAssist::Strong.intensity());
        let c_red = daltonize_protan_linear(red, ProtanAssist::Strong.intensity());
        assert!(
            rgb_distance(simulate_protan_linear(c_blue, 1.0), simulate_protan_linear(c_yellow, 1.0)) > 0.7,
            "blue/yellow collapsed"
        );
        assert!(
            rgb_distance(simulate_protan_linear(c_blue, 1.0), simulate_protan_linear(c_red, 1.0)) > 0.4,
            "blue/red collapsed"
        );
    }

    #[test]
    fn protan_assist_cycle_percent_steps_and_labels() {
        let mut p = ProtanAssist::Off;
        let expected = [
            (ProtanAssist::Off, 0u8, 0u8, None),
            (ProtanAssist::Mild, 40, 1, Some("Protan 40%")),
            (ProtanAssist::Moderate, 70, 2, Some("Protan 70%")),
            (ProtanAssist::Strong, 100, 3, Some("Protan 100%")),
        ];
        for (mode, pct, steps, label) in expected {
            assert_eq!(p, mode);
            assert_eq!(p.percent(), pct);
            assert_eq!(p.steps(), steps);
            assert_eq!(p.toolbar_label(), label);
            p = p.next();
        }
        assert_eq!(p, ProtanAssist::Off);
    }

    #[test]
    fn dark_and_protan_compose_independently() {
        let dark_only = PageAppearance { mode: PageMode::Dark, protan: ProtanAssist::Off };
        let dark_protan = PageAppearance { mode: PageMode::Dark, protan: ProtanAssist::Strong };
        // White paper stays near-black in both.
        let p_dark = dark_only.transform_rgba_pixel([255, 255, 255, 255]);
        let p_both = dark_protan.transform_rgba_pixel([255, 255, 255, 255]);
        assert!(p_dark[0] < 20 && p_dark[1] < 20 && p_dark[2] < 20);
        assert!(p_both[0] < 20 && p_both[1] < 20 && p_both[2] < 20);
        // Red vs green chart colors on a dark page separate further under protan simulation
        // when ProtanAssist is enabled alongside Dark mode.
        let red = [200, 30, 30, 255];
        let green = [30, 120, 30, 255];
        let to_lin = |px: [u8; 4]| {
            [
                srgb_to_linear_exact(f32::from(px[0]) / 255.0),
                srgb_to_linear_exact(f32::from(px[1]) / 255.0),
                srgb_to_linear_exact(f32::from(px[2]) / 255.0),
            ]
        };
        let d_only = rgb_distance(
            simulate_protan_linear(to_lin(dark_only.transform_rgba_pixel(red)), 1.0),
            simulate_protan_linear(to_lin(dark_only.transform_rgba_pixel(green)), 1.0),
        );
        let d_both = rgb_distance(
            simulate_protan_linear(to_lin(dark_protan.transform_rgba_pixel(red)), 1.0),
            simulate_protan_linear(to_lin(dark_protan.transform_rgba_pixel(green)), 1.0),
        );
        assert!(d_both > d_only, "dark+protan should increase protan separation: {d_only} -> {d_both}");
    }
}
