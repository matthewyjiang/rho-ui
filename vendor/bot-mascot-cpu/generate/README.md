# CPU glass and metal

From `vendor/bot-mascot-cpu/generate`, build the standalone translator once (and again after changing it), then generate or check:

```sh
cargo build --locked
python3 generate.py /path/to/bot-mascot
python3 generate.py /path/to/bot-mascot --check
```

If Cargo uses a shared target directory, pass `--translator /path/to/debug/translate` to either Python command. `--check` translates into temporary files and exits nonzero for missing or byte-different output. Neither Python command runs Cargo. The renderer needs only `../src/generated/{glass,metal}_gen.rs`, not this tool.

`generate.py` pins the two WGSL files by SHA-256 in that checkout (revision `0b1911f456f3f5166541bbbec2399793b9afb8cfb9cdabf21321e23cae303f96`). Review the shader diff and each replacement before updating the pins. Each edit must match exactly once.

The last argument of `Uniforms::new` is `u32::from(moving)`. Both modes use a smooth edge at every size. Stills otherwise use the original shader. In motion on the finer grid (140 px and up): clip rays to the body slab, take longer steps with fewer refinements, omit the metal self-reflection and skip faded grain. Glass uses 44 rather than 64 march steps in motion.

`src/main.rs` is the naga-rust-back translator. It delegates texture reads and `map_sdf` to the renderer and routes `smoothstep`, `fract` and `select` through its helpers. Keep those substitutions when updating naga-rust: version 0.5.1 misorders smoothstep arguments and handles negative fractions differently from WGSL.
