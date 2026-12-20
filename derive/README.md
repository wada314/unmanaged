# unmanaged-derive

Procedural derive macros for [`unmanaged`](https://crates.io/crates/unmanaged):

- `#[derive(CloneIn)]`
- `#[derive(DefaultIn)]`
- `#[derive(DeallocateIn)]`

This crate is normally enabled through the `derive` feature of `unmanaged` rather than depended on directly:

```toml
[dependencies]
unmanaged = { version = "0.1", features = ["derive"] }
```

## License

Licensed under the Apache License, Version 2.0.
