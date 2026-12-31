# Axiomelt

Axiomelt is a library for creating and managing design tokens in a design system. It is built on top of the Design Tokens specification.

## Vision

The vision of Axiomelt is to provide simple, flexible, and powerful tools for creating and managing design tokens. We want to make it easy for designers and developers to create and maintain design systems that are consistent, scalable, and easy to use.

In most cases, designers and developers speak different languages. Designers use tools like Figma, Sketch, and Adobe XD to create designs, while developers use code to implement those designs. Axiomelt aims to bridge this gap by providing a common language for both designers and developers to communicate about design tokens.

Axiomelt is designed to the Design Tokens Community Group specification, which is a standard for design tokens. By adhering to this specification, Axiomelt ensures that design tokens created with the library are compatible with a wide range of tools and platforms.

Below are a list of desired products / features that we want to build with Axiomelt:

- A design token editor that allows designers to create and manage design tokens in a visual interface.
  - Graphing support to visualize the relationships between tokens.
  - Tree view to organize tokens in a hierarchical structure.
- A CLI tool that allows developers to export design tokens to various formats (e.g., JSON, CSS, SCSS, etc.) and integrate them into their projects.
- A plugin for design tools (e.g., Figma, Sketch, Adobe XD) that allows designers to sync design tokens from their design files to the Axiomelt library.
- A web-based platform for sharing and collaborating on design tokens with team members and stakeholders.
- A way to integrate with version control systems (e.g., Git) to track changes to design tokens over time and collaborate with other team members.
- A way to sync design tokens with design systems and component libraries to ensure consistency across all platforms and tools.

## Why?

Axiomelt is a personal project of mine. I am learning about design tokens, design systems, web development, and components. I come from a background of embedded software development, but I want to expand and make tools that work with me.

I also have been on a journey to learn about user experience design and user interface design. I have been on a journey to learn about accessibility and inclusive design. I want to make tools that are accessible and inclusive for everyone.

I believe in the power of open source software and the community. This is just a personal project, but if you find it useful, please let me know!

## CLI configuration schema

Regenerate the JSON Schema for `axiomelt.toml` from the CLI configuration types:

```sh
cargo run --manifest-path crates/Cargo.toml -p axiomelt-cli --bin generate-config-schema > config.schema.json
```

The generator writes JSON to standard output. TOML files can reference the schema with
`#:schema` followed by a path relative to the TOML file.
The CLI uses camelCase keys such as `logLevel` and `resolveAliases`;
configuration inheritance via `extends` is not implemented.

## Checking a project

```sh
axiomelt check tokens.resolver.json
axiomelt check --config
axiomelt --config path/to/axiomelt.toml check --config
```

Resolver checks compile every combination of modifier contexts and report compiler
diagnostics without writing output files. `check --config` validates and prints the
effective configuration after defaults, environment variables, and CLI overrides
are applied. It validates recognized fields; unknown configuration keys are ignored.
If the default configuration file is absent, defaults are used; an
explicitly selected configuration file must exist. Both checks can be requested
together with `check tokens.resolver.json --config`.

## Inspecting tokens

`inspect` traces a token or group through a resolver document or a single token file:

```sh
axiomelt inspect tokens.resolver.json color.primary     # one token
axiomelt inspect tokens.resolver.json color             # a group
axiomelt inspect tokens.resolver.json color.primary --set theme=dark
axiomelt inspect colors.tokens.json --json              # the whole file, as JSON
```

A token report shows the resolved and authored values, alias chain, references in both directions, metadata,
and every layer that defined the token. Without `--set`, every modifier context is traced and identical results
are grouped together. A group report lists its tokens with their values; use `--json` for tooling.

## CSS output

The CSS build is experimental. For example:

```sh
cargo run --manifest-path crates/Cargo.toml -p axiomelt-cli --bin axiomelt-cli -- build crates/test/test.resolver.json
```

It writes analyzed token values to `output/css/output.css`, including context-specific
overrides. Color tokens use CSS Color 4 syntax,
preserving missing components and alpha; the optional DTCG hex fallback is not emitted.
Whole-token aliases are preserved as CSS variables unless `css.resolveAliases` is enabled.
References inside composite values are currently resolved to literals.

Borders, shadows, and transitions normally use CSS shorthand values.
`css.expandComposites = true` emits their components instead, such as
`--button-border--width` and `--shadow--0--blur`. Shadow indices start at zero;
the expanded `--inset` value is `true` or `false`. Typography always emits its
five components, such as `--body--font-family` and `--body--letter-spacing`.
Gradients always emit indexed `--color` and `--position` components because DTCG
does not specify a gradient shape or direction. Custom dashed strokes emit
`--dash-array` and `--line-cap`; borders using them emit separate color, width,
and style components. These split tokens have no aggregate variable. Aliases
to split tokens produce a variable for each corresponding component.

## Tailwind CSS output

Set `tailwind.enabled = true` to write raw CSS variables and resolver context
variants to `output/tailwind/output.css`. This output does not generate Tailwind
theme utilities; import the generated file from your Tailwind CSS entrypoint and
map the variables to utilities there with `@theme inline`:

```css
@import "tailwindcss";
@import "../output/tailwind/output.css";

@theme inline {
  --color-primary: var(--color-brand);
}
```

Resolver variants are generated as `@custom-variant` directives named
`{modifier}-{context}` (for example, `theme-dark:`), matching the
`data-{modifier}` attributes used by the context-specific variable overrides.

Tailwind output uses the CSS options for variable naming and value conversion,
including `css.prefix`, `css.resolveAliases`, and `css.expandComposites`.

`css.prefix` prepends the given prefix and a hyphen to variable names. Name
collisions are errors. Negative border widths, shadow blurs, and transition
durations cannot be used in CSS shorthand; enable `expandComposites` to emit
their individual values instead.
