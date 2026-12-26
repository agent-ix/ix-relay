---
id: FR-080
title: "Ship agent-msg as the ix relay module"
type: FR
relationships:
  - target: "ix://agent-ix/ix-cli/spec/functional/optional/FR-200"
    type: depends_on
  - target: "ix://agent-ix/ix-cli/spec/functional/optional/FR-201"
    type: depends_on
  - target: "ix://agent-ix/ix-module/FR-001"
    type: depends_on
---
# FR-080: Ship agent-msg as the ix relay module

## Description

The repository SHALL package the released `agent-msg` program as the `ix` module
`agent-ix/relay`, one package for each platform, so that `ix relay <arguments>`
runs `agent-msg <arguments>`.

## Behavior

- `module/ix-module.toml` SHALL claim the `relay` root with one passthrough route
  at the root, so that `ix` passes every argument, stream and the exit status
  through. `ix relay --help` shows the module's help, which is the rule of the
  host.
- The platforms are `linux/x86_64`, `linux/aarch64` and `macos/aarch64`.
- `make module-package` SHALL write each package and `ix-index.json` with the
  `ix-module-release` tool of quire-cli at a full commit, so that one package
  format and one digest exist.
- Each package holds the manifest, `bin/agent-msg` and one test case.
- The module holds no service. `relay-watcher` stays a standalone install with its
  own service units, and no unit starts `agent-msg`.
- Agents and hooks keep calling `agent-msg` by name. The module changes neither
  the standalone program nor the plugin hooks.
- `agent-msg` has no command that replaces its own program. The module copy is
  updated by `ix`, and the standalone copy as before.
- The variables the host passes to the module are those of
  [ix-cli FR-201](ix://agent-ix/ix-cli/spec/functional/optional/FR-201). The
  manifest cannot add one.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-080-AC-1 | The checked-in manifest parses as a module manifest, claims `relay` with one passthrough route to `bin/agent-msg` at the root, and names the three platforms. | Test |
| FR-080-AC-2 | `make module-package` installs `ix-module-release` at a full commit and runs `package` with one `agent-msg` binary for each platform of the manifest, and no other. It stops when no version is given. | Test |
| FR-080-AC-3 | The `relay-watcher` service units start `relay-watcher` by its standalone path, and no service unit of the repository starts `agent-msg`. | Test |
| FR-080-AC-4 | `ix relay <arguments>` and `agent-msg <arguments>` give the same streams and exit status, inside and outside a Herdr pane, except for a help flag before any subcommand. | Demonstration |

## Dependencies

- [ix-cli FR-200](ix://agent-ix/ix-cli/spec/functional/optional/FR-200) reserves the root.
- [ix-module FR-001](ix://agent-ix/ix-module/FR-001) is the manifest contract.
