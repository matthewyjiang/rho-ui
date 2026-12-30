# CPU material passes

Based on [bot-mascot](https://github.com/orbiq-one/bot-mascot), SHA-256 `bc5cbdd322e0d9ac3672330e5dfdc04ad0d84832fde1377393d4bfeb186bfbe5`, like [core](../bot-mascot-core). Preserve both MIT notices. Use core's checkout instructions. The renderer and gallery also match `0b1911f456f3f5166541bbbec2399793b9afb8cfb9cdabf21321e23cae303f96`.

On updates, from `crates/bot-mascot-render/src`:

- Copy `socket.rs`, `shape.rs`, `fluffy/dye.rs`, `glass/sdf.rs`, the CPU parts of the two `mod.rs` files and `paint.rs` (through `paint_lod`).
- Copy `fluffy/mesh.rs` but remove the unordered triangle set in `merge_mesh` and its imports. Folded triangles with opposite windings need both faces after simplification. Keeping just one opens holes above the eyes with back-face culling.
- Compare `coat.rs` with the fluffy shader and renderer. It rasterizes matte triangles and fluffy strands with four coverage samples per pixel. Motion skips shells and distant hairs and draws half as many wider, shorter strands.
- Follow [the generator](generate/README.md) for glass and metal. Check `lens.rs` against the bindings, texture sampling and surface placement. The generated shaders keep the original ray march at rest but smooth the outline in both modes.
- Refresh [the reference images](../../crates/rho-ui-mascot) and compare the actual pictures before updating tolerances. No GPU code or translation tools run in an application build.

When an editor reuses a still, only the colours change. `coat.rs` saves the nearest triangle IDs at the four sample positions but no depths. The glass and metal generator splits the initial intersection and normal out of `trace_ray`; `lens.rs` keeps one normal and depth per ray, including misses. Its lookup order depends only on the fixed volume, view, pixel grid and edge test. Don't move colour-dependent work into these passes or change which rays are traced based on a colour. Moving pictures always compute fresh coverage and intersections.

For metal and glass, `lens.rs` bounds the ray scan by projecting occupied strips of the baked field. A trilinear sample cannot hit without a nonnegative corner, and each strip includes the adjoining cells. `coat.rs` clips triangle bounds as integers: inside the nonnegative raster, truncation is floor.
