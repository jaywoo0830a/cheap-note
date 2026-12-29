//! Compact, immutable geometry for the dense part of a page. One instance
//! draws the same disc and adjoining quad as the CPU triangle path. New
//! strokes can follow it in the ordinary vertex buffer until the next rebuild.
use super::*;
use note_format::ink::{Stroke, DISC_RIM};
use std::mem::MaybeUninit;

// One centre, nine rim points (including the end of the last arc), then
// four quad corners. The last disc has a zero-area quad.
const INDICES: [u16; 30] = [
    0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5, 0, 5, 6, 0, 6, 7, 0, 7, 8, 0, 8, 9, 10, 11, 12, 10, 12, 13,
];

#[repr(C)]
#[derive(Clone, Copy)]
struct Stamp {
    centre: [f32; 2],
    radius: f32,
    colour: [u8; 4],
    quad: [[f32; 2]; 4],
}
const _: () = assert!(std::mem::size_of::<Stamp>() == 48);

pub(super) struct Pipelines {
    solid: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    stencil: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    indices: Retained<ProtocolObject<dyn MTLBuffer>>,
}

impl Pipelines {
    pub(super) fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
    ) -> Option<Self> {
        // SAFETY: Metal copies exactly the initialized u16 index array.
        let indices = unsafe {
            device.newBufferWithBytes_length_options(
                NonNull::from(&INDICES).cast(),
                std::mem::size_of_val(&INDICES),
                MTLResourceOptions::StorageModeShared,
            )
        }?;
        Some(Self {
            solid: pipeline(device, library, "stamp_vertex", "solid_fragment")?,
            stencil: pipeline(device, library, "stamp_vertex", "stencil_fragment")?,
            indices,
        })
    }
}

pub(super) struct Batch {
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    count: usize,
    bands: Vec<std::ops::Range<usize>>,
    pub(super) vertices: usize,
}

impl Surface {
    pub(super) fn batch_ink(
        &mut self,
        ink: &Ink,
        mapping: &Mapping,
        cull: Bounds,
    ) -> Option<Batch> {
        self.stamps.as_ref()?;
        if !mapping.is_identity()
            || ink.selection.is_some()
            || ink.lasso.is_some()
            || ink.offset != (0., 0.)
            || ink.selected.iter().any(|s| *s)
        {
            return None;
        }
        let visible = || {
            ink.strokes
                .iter()
                .map(Arc::as_ref)
                .filter(|s| s.outline.len() >= 3 && s.visible_in(cull))
        };
        // Count first so the CPU can write directly into a fresh Metal
        // buffer. Only pen taps need a temporary triangulation for sizing.
        let mut count = 0usize;
        let mut dots = Vec::new();
        let mut taps = Vec::new();
        let is_line = |s: &Stroke| !s.discs.is_empty() && s.discs.len() == s.sides.len();
        for stroke in visible() {
            if is_line(stroke) {
                count += stroke.discs.len();
            } else {
                let from = dots.len();
                fill(
                    &mut dots,
                    &mut self.scratch,
                    &mut self.sweep,
                    stroke,
                    mapping,
                    (0., 0.),
                    ink_colour(stroke.color),
                );
                taps.push(from..dots.len());
            }
        }
        if count < cache::MIN_VERTICES / INDICES.len() {
            return None;
        }
        count += dots.len() / 3;
        let bytes = count.checked_mul(std::mem::size_of::<Stamp>())?;
        let upload = Instant::now();
        let buffer = self
            .device
            .newBufferWithLength_options(bytes, MTLResourceOptions::StorageModeShared)?;
        self.stage_uploaded += upload.elapsed();
        // SAFETY: this is a new CPU-accessible allocation of exactly count
        // stamps. Metal's buffer base is aligned for f32. No encoder has the
        // buffer yet. Each slot is written before the batch can be submitted.
        let data = unsafe {
            std::slice::from_raw_parts_mut(
                buffer.contents().cast::<MaybeUninit<Stamp>>().as_ptr(),
                count,
            )
        };
        let mut taps = taps.into_iter();
        let mut bands = Vec::new();
        let mut vertices = 0;
        let mut written = 0;
        for stroke in visible() {
            let start = written;
            let colour = ink_colour(stroke.color);
            if is_line(stroke) {
                written += stroke.discs.len();
                stamp(&mut data[start..written], stroke, Vertex::rgb(colour));
                vertices += stroke.discs.len() * INDICES.len() - 6;
            } else {
                // Preserve the exact sweep and paint order using one half
                // of the quad for each triangle and a zero-radius disc.
                let triangles = &dots[taps.next()?];
                for t in triangles.as_chunks::<3>().0 {
                    let [a, b, c] = [0, 1, 2].map(|i| [t[i].x, t[i].y]);
                    data[written].write(Stamp {
                        centre: a,
                        radius: 0.,
                        colour: t[0].colour,
                        quad: [a, b, c, c],
                    });
                    written += 1;
                }
                vertices += triangles.len();
            }
            record_band(&mut bands, start..written, colour);
        }
        debug_assert_eq!(written, count);
        self.uploaded_bytes += bytes as u64;
        self.upload_count += 1;
        Some(Batch {
            buffer,
            count: written,
            bands,
            vertices,
        })
    }

    pub(super) fn paint_batch(&self, pass: &mut InkPass<'_>, transform: Transform) {
        let (Some(batch), Some(pipelines)) = (&self.batch, &self.stamps) else {
            return;
        };
        let mut stamps = InkPass {
            solid: &pipelines.solid,
            stencil: &pipelines.stencil,
            pipeline: None,
            ..*pass
        };
        stamps.place(transform);
        // SAFETY: the shader indexes nine packed float2 values in slot 3.
        unsafe {
            stamps.encoder.setVertexBytes_length_atIndex(
                NonNull::from(&*DISC_RIM).cast(),
                std::mem::size_of_val(&*DISC_RIM),
                3,
            );
        }
        runs(0..batch.count, &batch.bands, |range, mask| {
            stamps.bind(mask);
            // SAFETY: each run lies inside the initialized batch. All 30
            // indices address one of fourteen vertices generated per instance.
            unsafe {
                stamps.encoder.setVertexBuffer_offset_atIndex(
                    Some(&batch.buffer),
                    range.start * std::mem::size_of::<Stamp>(),
                    0,
                );
                stamps.encoder.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount(
                    MTLPrimitiveType::Triangle,
                    INDICES.len(),
                    objc2_metal::MTLIndexType::UInt16,
                    &pipelines.indices,
                    0,
                    range.len(),
                );
            }
        });
        pass.pipeline = None;
        pass.mask = stamps.mask;
    }
}

fn stamp(data: &mut [MaybeUninit<Stamp>], stroke: &Stroke, colour: [u8; 4]) {
    for (i, (slot, disc)) in data.iter_mut().zip(&stroke.discs).enumerate() {
        let [left, right] = stroke.sides[i];
        let [next_left, next_right] = stroke.sides.get(i + 1).copied().unwrap_or([left, right]);
        slot.write(Stamp {
            centre: [disc.x, disc.y],
            radius: disc.radius,
            colour,
            quad: [left, next_left, next_right, right],
        });
    }
}
