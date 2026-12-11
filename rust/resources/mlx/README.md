`mlx.metallib` = `Cmlx.framework/Versions/A/Resources/default.metallib` (identical to its `mlx.metallib`) from
Ember 1.7.1: the non-JIT Metal kernels of MLX 0.31.1 (`ce45c52`, mlx-swift 0.31.6) compiled by Xcode 26.5.
Needed because this Mac has no `metal` compiler; MLX compiles every other kernel at run time (JIT mode).
See docs/rust-port/research/ml-stack.md §2.3. Checksums: SHA256SUMS.
