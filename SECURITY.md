# Security Policy

## Reporting a vulnerability

Please [report suspected vulnerabilities privately](https://github.com/moltapy/Meneau/security/advisories/new)
to the Meneau maintainers. Keep details out of public issues until a fix is available.

Include the affected crate and version, the platform you tested on, the
minimal reproduction, and what an attacker gains. A report is acknowledged
within a week as a target. If private reporting is unavailable, check the
[maintainer profile](https://github.com/moltapy) for a private contact method.
If none is listed, request a secure channel in an issue without disclosing any
vulnerability details. For coordinated disclosure you can also contact
[CERT/CC](https://www.kb.cert.org/vuls/report/).

## Version scope

Meneau 0.4.0 is a desktop framework release without a fixed LTS maintenance schedule.
Include the exact source revision in reports. Maintainers will assess affected
versions and possible fixes individually.

The optional `devtools` IPC service requires explicit binding. Report unexpected
activation, authentication failures that allow access, exposure of loopback
tokens or disclosure of application data privately. Remove credentials, private
text and screenshots from public reproductions.

## Scope

The framework is a desktop UI layer. Two areas are outside the scope of a
security report:

- Bugs in the upstream dependencies it resolves through Cargo, unless Meneau
  uses them in a way that makes the dependency itself unsafe.
- Rendering differences between the GPU and the CPU backend. The two
  backends are not promised to be pixel-identical.

A crash, a panic, or an out-of-bounds access reachable from a public API is
in scope. Report it even if the impact looks small: the repository does not
use `unsafe` outside the window layer, and every `unsafe` block there has a
SAFETY comment that the build checks.
