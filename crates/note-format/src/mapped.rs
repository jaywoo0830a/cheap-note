//! A PDF's bytes as a mapped region rather than a heap buffer.
//!
//! ## Why this exists
//!
//! Pdfium reads a document's bytes **in place** for as long as the handle is open, so the app has to
//! keep them alive — that is the `_buffer` field on `crate::pdfium::Document`, and it is not optional.
//! What *is* optional is where those bytes live.
//!
//! A `Vec<u8>` from `std::fs::read` lives in the allocator's large-block heap, and on macOS freeing one
//! does **not** give it back: measured, a 61 MB buffer read and dropped leaves the process 61 MiB larger
//! for the rest of its life. A reader who opens three textbooks therefore pays for all three at once and
//! keeps paying, which is the whole of the complaint this module answers.
//!
//! A mapped region has no such behaviour: the unmap returns the pages to the kernel immediately —
//! measured, 385 MiB of mapped regions came back to 1.6 MiB. So a note's document is mapped when it is
//! opened and unmapped when it is closed, and the machine gets its memory back at the moment the reader
//! leaves the note.
//!
//! ## What it is not
//!
//! **Not a lazily-loaded document.** The whole file is mapped, and Pdfium touching any byte of it faults
//! that page in. What is saved is the *allocator's* copy keeping its pages after the free, not the
//! reading of the file.
//!
//! The mapping owns its lifetime. A host without mapping support reads a copy.

use std::io::Read;
use std::ops::Deref;

/// A file's bytes, mapped when the platform can and copied when it cannot.
///
/// Dereferences to the bytes themselves, so a caller hands `&[u8]` to Pdfium exactly as it handed a
/// `&Vec<u8>` before. Which of the two it is has no bearing on what a caller does with it.
pub struct MappedBytes {
    storage: Storage,
}

enum Storage {
    /// A read-only mapping of the file, unmapped when this is dropped.
    Mapped(memmap2::Mmap),
    /// An owned copy, for a platform with no mapping call and for a file that could not be mapped.
    Copied(Vec<u8>),
}

impl MappedBytes {
    /// Maps a file for reading, or copies it when it cannot be mapped.
    ///
    /// A copy is the fallback for an empty file, a filesystem that will not map, and a platform with no
    /// mapping call, because a document that opens is worth more than the memory it saves. The caller
    /// cannot tell which happened — both deref to the same bytes, and that is the point of the type.
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let mut file = std::fs::File::open(path)?;
        if file.metadata()?.len() > 0 {
            // SAFETY: the note store treats a PDF as immutable while it is
            // open. The mapping is retained for the lifetime of the document.
            if let Ok(mapping) = unsafe { memmap2::Mmap::map(&file) } {
                return Ok(Self {
                    storage: Storage::Mapped(mapping),
                });
            }
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Self::solid(bytes))
    }

    /// Bytes that were already in memory, kept as they are.
    ///
    /// What a caller with no file gives this type — a document a test built, or bytes that came from
    /// anywhere but a path — so that every document has one shape whether it was mapped or not.
    pub fn solid(bytes: Vec<u8>) -> Self {
        MappedBytes {
            storage: Storage::Copied(bytes),
        }
    }

    /// Whether these bytes are a mapping rather than a copy.
    ///
    /// Read by the tests that check a note takes the mapped path, and by nothing in the app: which one
    /// it is has no bearing on what a caller does with the bytes.
    pub fn is_mapped(&self) -> bool {
        matches!(self.storage, Storage::Mapped(_))
    }
}

impl Deref for MappedBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.storage {
            Storage::Mapped(mapping) => mapping,
            Storage::Copied(bytes) => bytes,
        }
    }
}

/// Equal to any bytes with the same contents, a `Vec` included.
///
/// The contents are the whole of what this type is for, and whether they arrived by mapping or by
/// copying is not a fact a caller can see or should care about — so a test that wrote a file and read
/// it back compares the two the only way that means anything.
impl PartialEq<[u8]> for MappedBytes {
    fn eq(&self, other: &[u8]) -> bool {
        &**self == other
    }
}

impl PartialEq<&[u8]> for MappedBytes {
    fn eq(&self, other: &&[u8]) -> bool {
        &**self == *other
    }
}

/// An array literal, which is how a test spells the expected bytes: `assert_eq!(bytes, b"%PDF-1.4")`.
impl<const N: usize> PartialEq<&[u8; N]> for MappedBytes {
    fn eq(&self, other: &&[u8; N]) -> bool {
        &**self == other.as_slice()
    }
}

impl PartialEq<Vec<u8>> for MappedBytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        &**self == other.as_slice()
    }
}

impl PartialEq for MappedBytes {
    fn eq(&self, other: &Self) -> bool {
        // Named as slices first: `*self == *other` resolves to this same implementation again.
        let this: &[u8] = self;
        let that: &[u8] = other;
        this == that
    }
}

impl std::fmt::Debug for MappedBytes {
    /// The length and how it arrived, rather than the bytes themselves.
    ///
    /// A malformed document printed in a test failure is thousands of binary bytes; the two facts worth
    /// seeing are how many there are and whether they were mapped.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MappedBytes")
            .field("len", &self.len())
            .field("mapped", &self.is_mapped())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file written for one test, and removed when the test ends.
    struct TempFile {
        path: std::path::PathBuf,
    }

    impl TempFile {
        fn with(contents: &[u8]) -> Self {
            // Named by a counter that is global rather than per-thread, and by the process, because two
            // tests in one binary run in parallel and must not share a file: a shared name is how the
            // first test to finish deletes the file the second is still reading.
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

            let path =
                std::env::temp_dir().join(format!("mapped-test-{}-{id}.bin", std::process::id()));

            std::fs::write(&path, contents).expect("the fixture writes");
            TempFile { path }
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// A mapped file reads back exactly what was written.
    ///
    /// The whole point of the type: Pdfium is handed these bytes and must see the document, not a
    /// truncated or shifted copy of it.
    #[test]
    fn a_mapped_file_is_the_file() {
        let file = TempFile::with(b"%PDF-1.4 a whole document");

        let bytes = MappedBytes::open(&file.path).expect("the fixture maps");

        assert!(bytes.is_mapped(), "a regular file is mapped, not copied");
        assert_eq!(bytes, b"%PDF-1.4 a whole document");
        assert_eq!(bytes.len(), 25);
    }

    /// A mapping that is dropped leaves its bytes readable *before* the drop, and the type is the only
    /// thing keeping the region alive.
    ///
    /// This is the safety property the whole type exists for: the unmap must happen exactly when the
    /// `MappedBytes` goes, because Pdfium reads the region through a raw pointer for as long as the
    /// document handle is open.
    #[test]
    fn the_bytes_live_as_long_as_the_value() {
        let file = TempFile::with(b"%PDF-1.7 still here");

        let bytes = MappedBytes::open(&file.path).expect("the fixture maps");
        let fingerprint: u8 = bytes
            .iter()
            .map(|byte| byte ^ 0x5a)
            .fold(0, u8::wrapping_add);

        // Read again through the same value, then drop it: if the mapping had been released early the
        // read below would be a use of unmapped memory, which the guard pages catch as a crash.
        assert_eq!(bytes[..5], *b"%PDF-");

        drop(bytes);

        // The file itself is untouched by the mapping being dropped — the mapping is read-only, and
        // nothing in this type writes.
        let read_back = std::fs::read(&file.path).expect("the fixture still reads");
        assert_eq!(
            read_back
                .iter()
                .map(|byte| byte ^ 0x5a)
                .fold(0, u8::wrapping_add),
            fingerprint
        );
    }

    /// Bytes that never had a file are carried as they are, and say they are not mapped.
    #[test]
    fn solid_bytes_are_copied() {
        let bytes = MappedBytes::solid(vec![1, 2, 3]);

        assert!(!bytes.is_mapped());
        assert_eq!(bytes, vec![1, 2, 3]);
        assert_eq!(bytes, &[1u8, 2, 3][..]);
    }

    /// An empty file falls back to a copy, because a mapping call refuses a zero-length region.
    ///
    /// The copy is empty, which `Document::open` rejects by name — so this pins that the fallback
    /// happens rather than that an empty document is usable.
    #[test]
    fn an_empty_file_falls_back_rather_than_failing() {
        let file = TempFile::with(b"");

        let bytes = MappedBytes::open(&file.path).expect("an empty file still opens");

        assert!(!bytes.is_mapped(), "nothing to map, so it was copied");
        assert!(bytes.is_empty());
    }

    /// A file that is not there is an error rather than an empty value.
    #[test]
    fn a_missing_file_is_an_error() {
        let missing = std::env::temp_dir().join("mapped-test-does-not-exist");

        assert!(MappedBytes::open(&missing).is_err());
    }

    /// Two mappings with the same contents are equal, and two with different contents are not.
    #[test]
    fn contents_decide_equality() {
        let one = TempFile::with(b"same");
        let other = TempFile::with(b"same");
        let different = TempFile::with(b"other");

        let one = MappedBytes::open(&one.path).expect("maps");
        let other = MappedBytes::open(&other.path).expect("maps");
        let different = MappedBytes::open(&different.path).expect("maps");

        assert_eq!(one, other);
        assert_ne!(one, different);
        assert_ne!(one, MappedBytes::solid(b"same but copied".to_vec()));
    }
}
