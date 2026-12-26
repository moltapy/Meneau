# Meneau roadmap

> This document describes 0.3.1. For 0.4.0 see the [developer guide](https://moltapy.github.io/Meneau/en-index.html) and [migration notes](implementation/0.4.0-migration.en.md).

Meneau 0.3.1 delivers one read-only view model, scoped tasks, incremental scene
patches, three-tier custom graphics surfaces, controlled editing, a 30-frame F12
inspector, semantic automation, and declarative asset reload. See
[migration](migration-0.3.md) for breaking changes from 0.2.

## Next milestones (0.3.x & beyond)

1. Expand physical desktop hardware verification for Linux X11 and Linux Wayland
   (currently Tier 2 CI-verified / experimental in the
   [platform matrix](verification/0.3.1-matrix.md)), plus mixed-DPI and Intel
   macOS checks.
2. Investigate an optional Rust view reload adapter for 0.3.x. Current reload
   covers themes, keymaps, catalogs, and custom WGSL shaders.
3. Add native macOS and Linux system tray support and Linux file selection in
   file managers.
4. Conduct a workspace-wide compatibility review across all nine crates ahead of
   1.0 API stabilization.

Propose changes through an [RFC](https://github.com/moltapy/Meneau/issues/new?template=rfc_proposal.yml).
