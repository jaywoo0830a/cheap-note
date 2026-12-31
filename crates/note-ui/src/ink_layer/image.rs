//! One copy of a cached page per window. The first successful upload replaces
//! the raster buffer with the host texture. A failed upload can be retried.

use std::any::Any;
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageFormat {
    Bgra,
    Grayscale,
}

#[derive(Clone, Copy, Debug)]
pub struct PageLayout {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub format: PageFormat,
}

impl PageLayout {
    pub(crate) fn new(width: usize, height: usize, format: PageFormat) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        // PDFium requires each scanline to be aligned to four bytes.
        let stride = match format {
            PageFormat::Bgra => width.checked_mul(4)?,
            PageFormat::Grayscale => width.checked_next_multiple_of(4)?,
        };
        stride.checked_mul(height)?;
        Some(Self {
            width,
            height,
            stride,
            format,
        })
    }
}

#[derive(Debug)]
enum Storage {
    Pixels(Vec<u8>),
    Texture(Box<dyn Any>),
}

/// Each image belongs to a single window and its renderer. Keeping the
/// resource here gives it exactly the lifetime of the cache and visible page.
#[derive(Debug)]
pub struct PageImage {
    layout: PageLayout,
    storage: RefCell<Storage>,
}

impl PageImage {
    pub fn new(layout: PageLayout, bytes: Vec<u8>) -> Option<Self> {
        let expected = PageLayout::new(layout.width, layout.height, layout.format)?;
        if expected.stride != layout.stride || bytes.len() != layout.stride * layout.height {
            return None;
        }
        Some(Self {
            layout,
            storage: RefCell::new(Storage::Pixels(bytes)),
        })
    }

    pub fn layout(&self) -> PageLayout {
        self.layout
    }

    /// The host supplies its own retained texture type. The upload must finish
    /// reading the bytes before returning a handle. No platform API lives here.
    pub fn texture<T: Clone + 'static>(
        &self,
        upload: impl FnOnce(PageLayout, &[u8]) -> Option<T>,
    ) -> Option<T> {
        let mut storage = self.storage.try_borrow_mut().ok()?;
        match &*storage {
            Storage::Texture(texture) => texture.downcast_ref::<T>().cloned(),
            Storage::Pixels(bytes) => {
                let texture = upload(self.layout, bytes)?;
                *storage = Storage::Texture(Box::new(texture.clone()));
                Some(texture)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn pixels(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.storage.borrow(), |s| match s {
            Storage::Pixels(bytes) => bytes.as_slice(),
            Storage::Texture(_) => panic!("pixels already uploaded"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn upload_retries_then_replaces_the_pixels_until_eviction() {
        let layout = PageLayout::new(3, 2, PageFormat::Grayscale).unwrap();
        assert_eq!(layout.stride, 4);
        let image = PageImage::new(layout, vec![123; 8]).unwrap();
        assert!(image.texture::<u32>(|_, _| None).is_none());
        let token = image
            .texture(|_, bytes| {
                assert_eq!(bytes, &[123; 8]);
                Some(Rc::new(9))
            })
            .unwrap();
        let weak = Rc::downgrade(&token);
        drop(token);
        assert!(matches!(*image.storage.borrow(), Storage::Texture(_)));
        assert_eq!(
            *image
                .texture::<Rc<i32>>(|_, _| panic!("uploaded again"))
                .unwrap(),
            9
        );
        drop(image);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn incomplete_rows_and_overflows_are_rejected() {
        assert!(PageLayout::new(usize::MAX, 2, PageFormat::Bgra).is_none());
        let mut layout = PageLayout::new(3, 2, PageFormat::Bgra).unwrap();
        assert!(PageImage::new(layout, vec![0; 23]).is_none());
        layout.stride = 2;
        assert!(PageImage::new(layout, vec![0; 4]).is_none());
    }
}
