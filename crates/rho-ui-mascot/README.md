# Bot portraits

`Look::default()` starts a new bot as an orange flat cat at depth 6. `BODIES` and `EYES` list the named RGB swatches in editor order. Use `automatic_eyes(body, material)` until the user chooses an eye colour.

The optional `discord-png` feature enables `discord_png(&look)`. It centres a 232 px still in a transparent 256 px square and returns PNG bytes. The caller checks the protocol size limit. The feature is off by default.

`still` returns straight RGBA8. Cache that image by `Look` and side, not the renderer. Keep one `Moving` per visible working portrait and size. Use absolute elapsed time since work began; late or skipped ticks are fine. The ribbon adds `side.div_ceil(6)` pixels on either side. Drop it when work stops. Stop scheduling frames while hidden; use the still for reduced motion. Validate depth (3 through 8) before drawing. Unknown shape: use the original face. Unknown material: use flat.

Prepare and draw off the UI thread where possible, even for stills. Rho UI runs its web page on one thread. There, yield to the browser between expensive pictures. Use at most 56 px for tiles and the initial flat drafts, not for saved stills. On a colour change, keep the old finish until its replacement is ready. Draw the big preview first at its display size (up to 160 px for fluffy, 240 px for metal, and 320 px otherwise). On WebKit a 320 px still blocked the page for up to 222 ms for fluffy and 219 ms for metal, against 140 and 136 ms at 240 px. Under load the fluffy preview took up to 216 ms at 240 px in the editor. The renderer never silently changes a requested size.

## Comparison after a vendor update

Follow [the material update instructions](../../vendor/bot-mascot-cpu). `src/reference/cat.png` stacks pairs of 56 px squares in `Material::ALL` order, still then working. Draw `assets/faces/cat.json` using upstream `AvatarRenderer::render_viewport`, origin (0,0), span 100, depth 6, body #f8a01c, eyes #1c1d21. Use reduced motion at rest. For work step the default animator in Working at 0 then 750 ms and use its gaze, age and blend at 0.75 seconds. Convert premultiplied bytes to straight before saving. The original sheet used Vulkan on NVIDIA GeForce RTX 3060, driver 550.163.01.

`cargo test -p rho-ui-mascot` compares premultiplied channels without the neutral rim for near-black or near-white bodies and without the size-independent body tint on soft and glass. Flat and soft matched exactly, matte and still fluffy averaged under 0.12/255. Working fluffy and the smooth edges of glass and metal averaged 1.7 to 1.92. The test allows 0.5 and 2.5 respectively for platform variation.

## Working icons

Use `Moving::new(look, look.material.motion_side(side))`. Keep the layout size and scale the result, including both ribbon margins. Only fluffy, metal and glass are capped at 64 raster pixels (2× for a 32-point icon). At that size the ribbon still moves at full cadence, unlike a 10 fps cap. There is no loop cache: working turns and blinks have different, seed-dependent schedules. Keep 25 fps on phone and 15 on desktop and web. Prepare with `Moving::new` and call `frame` off the UI thread, one frame at a time. `Moving`, `Look` and `Frame` are `Send + 'static`.

Keep the full-size still for low power and reduced motion. While it is being made, show `still(&Look { material: Material::Flat, ..look }, side)` with the same shape and colours. Include preparation in that budget: roughly 6 ms for most shapes and 17 ms for bear on the ARM Linux runner, not measured on an iPhone.

## Trying colours

Keep a `Prepared` for each visible combination of shape, material, depth and raster side, and call its `still(body, eyes)` again when either colour changes. This saves geometry, and for the 3D finishes, the surface visible at rest. Soft keeps its last coloured sprite. Keep these painters off the UI thread too. Drop them when the editor closes or their combination is replaced. For a one-off or a saved avatar, `still` needs no retained painter.
