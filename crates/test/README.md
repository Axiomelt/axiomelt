# Test Project

Use this directory as the root of testing for the token foundry project.

The `spacing` modifier selects a shared `spacing.none` through `spacing.2xl`
scale. Its default `normal` scale is defined in `primitives/size.tokens.json`;
`compact` and `comfy` override it with aliases to the same size primitives.
For example, from `crates/`:

```sh
cargo run -p tokenfoundry-cli -- tree test/test.resolver.json --set spacing=compact
cargo run -p tokenfoundry-cli -- tree test/test.resolver.json --set spacing=comfy
```