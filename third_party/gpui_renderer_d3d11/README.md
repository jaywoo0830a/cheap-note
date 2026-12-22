# GPUI Direct3D 11 renderer

Source: [gpui_renderer_d3d11 0.3.0](https://crates.io/crates/gpui_renderer_d3d11/0.3.0),
commit `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, Apache-2.0.
The workspace patches only this renderer. All other Windows backend code comes from crates.io.

In `src/directx_renderer.rs`, change `CreateTargetForHwnd(hwnd, false)` to
`CreateTargetForHwnd(hwnd, true)`. GPUI draws the controls on the topmost target.
Cheap Note reserves the lower target for its Direct2D canvas. Requesting the same
target twice causes `DCOMPOSITION_ERROR_WINDOW_ALREADY_COMPOSED` at startup.

When upgrading, check the upstream target and remove this patch when GPUI uses the
topmost target itself. Verify that ink appears behind the toolbar on Windows.
See [Windows notes](../../doc/WINDOWS.md).
