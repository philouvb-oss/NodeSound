# NodeSound

A node-based audio editor for Linux, written in Rust with [egui](https://github.com/emilk/egui).

Early development: see [ROADMAP.md](ROADMAP.md).

## Build

```sh
cargo run --release -p ns-app
```

## Contributing

- `main` holds releases, `develop` is the integration branch.
- Each feature lives on a `feature/*` branch and reaches `develop` through a pull request with a green CI.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
