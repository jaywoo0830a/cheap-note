//! Retain the completed ink at native resolution. The only writes are a
//! full repaint or whole strokes appended in order. Both passes run on the
//! surface's command queue, so later loads see earlier committed writes.

use super::*;

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Buffer = Retained<ProtocolObject<dyn MTLBuffer>>;

// On small pages submitting the triangles directly is cheaper than a
// full-screen sample pass. Bound the extra colour storage on large displays.
pub(super) const MIN_VERTICES: usize = 256 * 1024;
const MAX_PIXELS: usize = 128 * 1024 * 1024 / (4 * SAMPLES);

#[derive(Clone, Copy)]
struct Snapshot {
    view: Transform,
    vertices: usize,
    bands: usize,
}

pub(super) struct Layer {
    colour: Texture,
    stencil: Texture,
    pad: [usize; 2],
    ready: Option<Snapshot>,
    preview: Option<Preview>,
    // Immutable between rebuilds. Multiple in-flight pans can read it.
    mesh: Option<(usize, Buffer)>,
}

pub(super) struct Draw {
    snapshot: Snapshot,
    quad: [PageVertex; 6],
    update: Option<(usize, usize, Buffer)>,
    repaint: bool,
    preview: Option<Preview>,
}

fn padding(w: usize, h: usize) -> Option<[usize; 2]> {
    if w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    let pad = [(w / 8).min(256), (h / 8).min(256)];
    Some(if (w + pad[0] * 2) * (h + pad[1] * 2) <= MAX_PIXELS {
        pad
    } else {
        [0, 0]
    })
}

// A whole-pixel pan preserves the sample grid and never needs refinement.
fn displacement(old: Transform, new: Transform, pad: [usize; 2]) -> Option<[f32; 2]> {
    if old.scale != new.scale {
        return None;
    }
    let delta = [new.shift[0] - old.shift[0], new.shift[1] - old.shift[1]];
    (0..2)
        .all(|i| delta[i].fract() == 0. && delta[i].abs() <= pad[i] as f32)
        .then_some(delta)
}

#[derive(Clone, Copy)]
struct Preview {
    view: Transform,
    due: Instant,
}

// Only transform the original, exact image. Chaining resampled previews
// would accumulate blur. Leave one texel for the bilinear filter's footprint.
fn projection(
    old: Transform,
    new: Transform,
    pad: [usize; 2],
    viewport: [usize; 2],
) -> Option<Rect> {
    let ratio = new.scale[0] / old.scale[0];
    if !(0.8..=1.25).contains(&ratio) {
        return None;
    }
    let axis = |i: usize| {
        let start = new.shift[i] - (old.shift[i] + pad[i] as f32) * ratio;
        let extent = (viewport[i] + 2 * pad[i]) as f32 * ratio;
        (start <= -1. && start + extent >= viewport[i] as f32 + 1.).then_some((start, extent))
    };
    let (x, width) = axis(0)?;
    let (y, height) = axis(1)?;
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

impl Layer {
    fn new(surface: &Surface) -> Option<Self> {
        let pad = padding(surface.width, surface.height)?;
        let size = [surface.width + pad[0] * 2, surface.height + pad[1] * 2];
        let colour = attachment(&surface.device, size, MTLPixelFormat::BGRA8Unorm, true)?;
        let stencil = attachment(&surface.device, size, STENCIL, false)?;
        Some(Self {
            colour,
            stencil,
            pad,
            ready: None,
            preview: None,
            mesh: None,
        })
    }

    fn preview_draw(&self, view: Transform, viewport: [usize; 2], vertices: usize) -> Option<Draw> {
        let snapshot = self.ready.filter(|s| s.vertices == vertices)?;
        let rect = projection(snapshot.view, view, self.pad, viewport)?;
        let now = Instant::now();
        // Cursor-only frames must not postpone refinement indefinitely.
        let preview = self.preview.filter(|p| p.view == view).unwrap_or(Preview {
            view,
            due: now + Duration::from_millis(40),
        });
        (now < preview.due).then(|| Draw {
            snapshot,
            repaint: false,
            quad: page_quad(rect, 1.),
            update: None,
            preview: Some(preview),
        })
    }

    pub(super) fn invalidate(&mut self) {
        self.ready = None;
        self.preview = None;
        self.mesh = None;
    }
}

impl Surface {
    pub(crate) fn refinement_due(&self, now: Instant) -> bool {
        self.ink_layer
            .as_ref()
            .and_then(|layer| layer.preview)
            .is_some_and(|p| now >= p.due)
    }

    pub(super) fn prepare_layer(&mut self, view: Transform, interactive: bool) -> Option<Draw> {
        if self.vertices() < MIN_VERTICES || self.ink_pipeline.is_none() {
            self.ink_layer = None;
            return None;
        }
        if self.ink_layer.is_none() {
            self.ink_layer = Layer::new(self);
        }
        let layer = self.ink_layer.as_mut()?;
        let pad = layer.pad;
        let saved = layer.ready.and_then(|saved| {
            let shift = displacement(saved.view, view, pad)?;
            Some((saved.view, shift, saved.vertices, saved.bands))
        });
        let (anchor, delta, start, band) = saved.unwrap_or((view, [0.; 2], 0, 0));
        if saved.is_none() && interactive && self.preview_pipeline.is_some() {
            if let Some(preview) =
                layer.preview_draw(view, [self.width, self.height], self.ink.len())
            {
                return Some(preview);
            }
        }
        let rect = Rect {
            x: delta[0] - pad[0] as f32,
            y: delta[1] - pad[1] as f32,
            width: (self.width + pad[0] * 2) as f32,
            height: (self.height + pad[1] * 2) as f32,
        };
        let snapshot = Snapshot {
            view: anchor,
            vertices: self.ink.len(),
            bands: self.translucent_ink.len(),
        };
        let mut draw = Draw {
            snapshot,
            repaint: saved.is_none(),
            quad: page_quad(rect, 1.),
            update: None,
            preview: None,
        };
        if start == snapshot.vertices {
            return Some(draw);
        }
        if saved.is_none() {
            if let Some((len, buffer)) = &layer.mesh {
                if *len == snapshot.vertices {
                    draw.update = Some((0, 0, buffer.clone()));
                    return Some(draw);
                }
            }
        }
        // A small append gets just its own bytes. Never modify a buffer
        // already in flight or copy the whole page into the next ring slot.
        let started = Instant::now();
        let (buffer, copied) = Self::upload(&self.device, &self.ink[start..], None);
        let buffer = buffer?;
        self.stage_uploaded += started.elapsed();
        self.uploaded_bytes += copied? as u64;
        self.upload_count += 1;
        layer.mesh = saved.is_none().then(|| (snapshot.vertices, buffer.clone()));
        draw.update = Some((start, band, buffer));
        Some(draw)
    }

    pub(super) fn encode_layer(
        &self,
        draw: &Draw,
        command: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Option<()> {
        if !draw.repaint && draw.update.is_none() {
            return Some(());
        };
        let layer = self.ink_layer.as_ref()?;
        let descriptor = MTLRenderPassDescriptor::new();
        // SAFETY: the render pass has colour attachment zero.
        let target = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
        target.setTexture(Some(&layer.colour));
        target.setLoadAction(if draw.repaint {
            MTLLoadAction::Clear
        } else {
            MTLLoadAction::Load
        });
        target.setClearColor(objc2_metal::MTLClearColor {
            red: 0.,
            green: 0.,
            blue: 0.,
            alpha: 0.,
        });
        target.setStoreAction(MTLStoreAction::Store);
        let mask = descriptor.stencilAttachment();
        mask.setTexture(Some(&layer.stencil));
        mask.setLoadAction(MTLLoadAction::Clear);
        mask.setStoreAction(MTLStoreAction::DontCare);
        mask.setClearStencil(STENCIL_EMPTY);

        let encoder = command.renderCommandEncoderWithDescriptor(&descriptor)?;
        let mut pass = self.ink_pass(
            &encoder,
            [layer.colour.width() as f32, layer.colour.height() as f32],
        );
        let mut transform = draw.snapshot.view;
        for (v, p) in transform.shift.iter_mut().zip(layer.pad) {
            *v += p as f32;
        }
        if draw.repaint {
            self.paint_batch(&mut pass, transform);
        }
        if let Some((start, band, buffer)) = &draw.update {
            pass.vertices_from(
                buffer,
                *start..draw.snapshot.vertices,
                &self.translucent_ink[*band..],
                transform,
            );
        }
        encoder.endEncoding();
        Some(())
    }

    pub(super) fn composite_layer(&self, pass: &mut InkPass<'_>, draw: &Draw) {
        let layer = self.ink_layer.as_ref().unwrap();
        let pipeline = if draw.preview.is_some() {
            &self.preview_pipeline
        } else {
            &self.ink_pipeline
        };
        pass.encoder
            .setRenderPipelineState(pipeline.as_ref().unwrap());
        pass.pipeline = None;
        // SAFETY: the encoder copies six page vertices. The sampled
        // attachment is multisampled and retained by the command buffer.
        unsafe {
            pass.encoder.setVertexBytes_length_atIndex(
                NonNull::from(&draw.quad).cast(),
                std::mem::size_of_val(&draw.quad),
                0,
            );
            pass.encoder
                .setFragmentTexture_atIndex(Some(&layer.colour), 0);
            pass.encoder.drawPrimitives_vertexStart_vertexCount(
                MTLPrimitiveType::Triangle,
                0,
                draw.quad.len(),
            );
        }
    }

    pub(super) fn commit_layer(&mut self, draw: Draw) {
        let layer = self.ink_layer.as_mut().unwrap();
        layer.ready = Some(draw.snapshot);
        layer.preview = draw.preview;
    }
}

#[cfg(test)]
mod tests;
