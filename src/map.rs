use image::RgbaImage;
use std::{
    path::{Path, PathBuf},
    result::Result,
};

// generic heightmap trait returns scalar from X and Y
pub trait Heightmap {
    fn at(&self, x: u32, y: u32) -> u32;
    fn size(&self) -> (u32, u32);
}

// generic colormap trait returns color from X and Y
pub trait Colormap {
    fn at(&self, x: u32, y: u32) -> [u8; 4];
    fn size(&self) -> (u32, u32);
}

// PNG based heightmaps
pub struct HeightmapPNG {
    maps: Vec<RgbaImage>,
    rgba_encoded: bool,
}

// Heightmap lookup
impl Heightmap for HeightmapPNG {
    fn at(&self, x: u32, y: u32) -> u32 {
        if self.rgba_encoded {
            self.maps
                .iter()
                .fold(0, |sum, m| sum + u32::from_be_bytes(m.get_pixel(x, y).0))
        } else {
            self.maps
                .iter()
                .fold(0, |sum, m| sum + m.get_pixel(x, y).0[0] as u32)
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.maps[0].width(), self.maps[0].height())
    }
}

// Heightmap image input
impl HeightmapPNG {
    pub fn new(images: Vec<&PathBuf>, rgba_encoded: bool) -> Result<Self, String> {
        let mut maps: Vec<RgbaImage> = vec![];
        for file in images {
            if let Ok(img) = image::open(file) {
                maps.push(img.to_rgba8());
            } else {
                return Err(format!("Could not open image {}", file.display()));
            }
        }
        Self::from_images(maps, rgba_encoded)
    }

    /// Construct from already-decoded images (web builds have no filesystem).
    pub fn from_images(maps: Vec<RgbaImage>, rgba_encoded: bool) -> Result<Self, String> {
        if maps.is_empty() {
            return Err("HeightmapPNG requires at least one image".to_string());
        }

        // check to ensure all images have the same dimensions
        let height = maps[0].height();
        let width = maps[0].width();
        for m in &maps {
            if m.height() != height || m.width() != width {
                return Err("Mismatched heightmap sizes".to_string());
            }
        }

        // return a reference to save on memory
        Ok(HeightmapPNG { maps, rgba_encoded })
    }

    /// Shrink every layer to `size`. HD (RGBA-encoded) maps use nearest
    /// neighbour so their packed heights stay valid.
    pub fn resized(self, size: (u32, u32)) -> Self {
        let nearest = self.rgba_encoded;
        HeightmapPNG {
            maps: self.maps.iter().map(|m| resize_image(m, size, nearest)).collect(),
            rgba_encoded: self.rgba_encoded,
        }
    }
}

// A completely flat heightmap
pub struct HeightmapFlat {
    width: u32,
    height: u32,
}

// The heightmap always returns 1... because it's flat
impl Heightmap for HeightmapFlat {
    fn at(&self, _x: u32, _y: u32) -> u32 {
        1
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

// Flat heightmap just has dimensions
impl HeightmapFlat {
    pub fn new((width, height): (u32, u32)) -> Result<Self, String> {
        // return a reference to save on memory
        Ok(HeightmapFlat { width, height })
    }
}

// PNG based colormap
pub struct ColormapPNG {
    source: RgbaImage,
}

/// Read a color from X, Y.
///
/// The code uses the pixel EXACTLY as the image holds it. A save file stores
/// brick colours in the same encoding as an image, thus no conversion is
/// necessary. An sRGB to linear conversion ran here by default before, and
/// `--lrgb` disabled it. That conversion only made each render darker than
/// its colormap.
impl Colormap for ColormapPNG {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.source.get_pixel(x, y).0
    }

    fn size(&self) -> (u32, u32) {
        (self.source.width(), self.source.height())
    }
}

// Colormap image input
impl ColormapPNG {
    pub fn new(file: impl AsRef<Path>) -> Result<Self, String> {
        if let Ok(img) = image::open(&file) {
            Ok(Self::from_image(img.to_rgba8()))
        } else {
            Err(format!("Could not open image {}", file.as_ref().display()))
        }
    }

    /// Construct from an already-decoded image (web builds have no filesystem).
    pub fn from_image(source: RgbaImage) -> Self {
        ColormapPNG { source }
    }

    /// Shrink the colormap to `size`, averaging colours.
    pub fn resized(self, size: (u32, u32)) -> Self {
        ColormapPNG { source: resize_image(&self.source, size, false) }
    }

    /// The decoded image of the colormap.
    ///
    /// The save embeds this image as its preview (`util::save_screenshot`).
    /// The accessor prevents a second decode of the same file.
    pub fn image(&self) -> &RgbaImage {
        &self.source
    }
}

/// How the source images are shrunk before any brick is built.
///
/// One pixel is one brick column, so the pixel count IS the footprint: at
/// micro size 1 a 17x17 image is a 17x17 micro build. Shrinking the image is
/// the only way to make a build smaller than one micro per source pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resize {
    /// Fit the longest side to this many pixels, keeping the aspect ratio.
    MaxSide(u32),
    /// Exactly this many pixels wide and tall, stretching if needed.
    Exact(u32, u32),
}

impl Resize {
    /// Parse `--resize`: `17` (longest side) or `17x17` (exact).
    pub fn parse(s: &str) -> Result<Self, String> {
        let bad = || format!("--resize expects N or WxH (e.g. 17 or 17x17), got '{s}'");
        let s = s.trim().to_lowercase();
        let r = if let Some((w, h)) = s.split_once('x') {
            Resize::Exact(
                w.trim().parse().map_err(|_| bad())?,
                h.trim().parse().map_err(|_| bad())?,
            )
        } else {
            Resize::MaxSide(s.parse().map_err(|_| bad())?)
        };
        match r {
            Resize::MaxSide(0) | Resize::Exact(0, _) | Resize::Exact(_, 0) => {
                Err("--resize dimensions must be at least 1 pixel".to_string())
            }
            r => Ok(r),
        }
    }

    /// The pixel size an image of `(w, h)` becomes.
    pub fn target(&self, (w, h): (u32, u32)) -> (u32, u32) {
        match *self {
            Resize::Exact(tw, th) => (tw, th),
            Resize::MaxSide(n) => {
                let long = w.max(h).max(1);
                if long <= n {
                    // Never enlarge: that adds bricks without adding detail.
                    (w, h)
                } else {
                    let scale = |v: u32| ((v as u64 * n as u64 + long as u64 / 2) / long as u64).max(1) as u32;
                    (scale(w), scale(h))
                }
            }
        }
    }
}

/// Resize one image to `(w, h)`. `nearest` keeps exact pixel values, which an
/// RGBA-encoded (HD) heightmap needs: blending its bytes would make garbage
/// heights. Everything else is averaged so detail shrinks smoothly.
pub fn resize_image(img: &RgbaImage, (w, h): (u32, u32), nearest: bool) -> RgbaImage {
    if img.dimensions() == (w, h) {
        return img.clone();
    }
    let filter = if nearest {
        image::imageops::FilterType::Nearest
    } else {
        image::imageops::FilterType::Triangle
    };
    image::imageops::resize(img, w, h, filter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_parses_and_fits() {
        assert_eq!(Resize::parse("17").unwrap(), Resize::MaxSide(17));
        assert_eq!(Resize::parse("17x9").unwrap(), Resize::Exact(17, 9));
        assert!(Resize::parse("0").is_err());
        assert!(Resize::parse("ax2").is_err());
        assert_eq!(Resize::MaxSide(17).target((1024, 512)), (17, 9));
        assert_eq!(Resize::MaxSide(17).target((512, 1024)), (9, 17));
        assert_eq!(Resize::MaxSide(17).target((10, 4)), (10, 4));
        assert_eq!(Resize::Exact(17, 17).target((1024, 512)), (17, 17));
        let img = RgbaImage::new(100, 50);
        assert_eq!(resize_image(&img, (17, 9), false).dimensions(), (17, 9));
    }

    /// **A brick has the colour of its colormap pixel.**
    ///
    /// This path applied an sRGB to linear transfer to each pixel by default,
    /// and `--lrgb` disabled it. The transfer made each render darker than its
    /// image. A save file stores brick colours in the same encoding as an
    /// image, thus no conversion is necessary. The transfer stays for the
    /// animation encoders. The last assertion shows that the colormap does not
    /// use it.
    #[test]
    fn colormap_pixels_reach_the_bricks_exactly_as_the_image_holds_them() {
        let mut img = RgbaImage::new(3, 1);
        img.put_pixel(0, 0, image::Rgba([12, 128, 250, 255]));
        img.put_pixel(1, 0, image::Rgba([255, 255, 255, 255]));
        // `--cull` reads the alpha channel, thus alpha must also stay.
        img.put_pixel(2, 0, image::Rgba([0, 0, 0, 128]));
        let map = ColormapPNG::from_image(img);

        assert_eq!(map.at(0, 0), [12, 128, 250, 255]);
        assert_eq!(map.at(1, 0), [255, 255, 255, 255]);
        assert_eq!(map.at(2, 0), [0, 0, 0, 128]);
        assert_eq!(map.size(), (3, 1));

        let converted = crate::util::to_linear_rgb([12, 128, 250, 255]);
        assert_ne!(
            map.at(0, 0),
            converted,
            "the colormap must not use the linear transfer, which gives {converted:?}"
        );
    }
}
