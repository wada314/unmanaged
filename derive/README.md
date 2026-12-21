# unmanaged-derive

Procedural derive macros for [`unmanaged`](https://crates.io/crates/unmanaged):

- `#[derive(CloneIn)]`
- `#[derive(DefaultIn)]` (supports `#[default]` on enum variants)
- `#[derive(DeallocateIn)]`

This crate is normally enabled through the `derive` feature of `unmanaged` rather than depended on directly:

```toml
[dependencies]
unmanaged = { version = "0.2", features = ["derive"] }
```

The allocator type is inferred from a unique `Allocator`-bounded type parameter, or added as a fresh type parameter on the generated `impl` when none is present. For unsupported shapes (unions, multiple `Allocator` parameters, concrete allocators, custom bounds, or a renamed `unmanaged` dependency), implement the traits manually.

## License

Licensed under the Apache License, Version 2.0.
