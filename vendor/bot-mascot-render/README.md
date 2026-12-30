# bot-mascot-render

`src/flat.rs` is `crates/bot-mascot-render/src/flat.rs` from [bot-mascot](https://github.com/orbiq-one/bot-mascot), at the same SHA-256 commit as [bot-mascot-core](../bot-mascot-core). Only rustfmt changed the source. The standalone manifest builds just that file against the sibling core and Rho UI's existing tiny-skia 0.12 instead of upstream's 0.11. No renderer selection, GPU backend or native runtime is needed.

Update both crates together. Follow the [core instructions](../bot-mascot-core/README.md) to check the revision and notices. Stage `flat.rs` as `src/flat.rs`, format it the same way, and compare it with this copy. Recheck tiny-skia compatibility, desktop and web, especially the working ribbon, eyes and translucent edges. Keep both MIT notices: [bot-mascot](LICENSE) and [Open Bot Avatar](LICENSE-open-bot-avatar).

The [face data](../../assets/faces) comes from Rho UI's existing Open Bot Avatar SVGs, not the upstream gallery. For each matching JSON, concatenate the original absolute paths in `defs` order (not the relative paths for extrusion). Before transforms, the eye center is the midpoint of the two rectangle centers, spacing is their horizontal distance, and scale is rectangle width divided by the model's four-unit eye width (Chat rounds down from 1.8125 to the maximum 1.8). Copy the body and eye fills into `bot_face.rs`. Keep the SVGs for still images.

Also copy `soft.rs` and `blit.rs` at that revision (only make `blit_bilinear` public), and copy the ten matching gallery JSON files from `gallery/`. Keep the root re-export of the flat drawing functions for existing callers. Update [the material passes](../bot-mascot-cpu) together with these.
