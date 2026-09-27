---
name: codebase-design
description: Shared vocabulary and principles for designing deep modules. Use when designing or restructuring a module's interface, deciding where a seam goes, making code more testable, or when another skill needs the module, interface, depth and seam terms.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills codebase-design
allowed-tools: read glob grep
---

# Codebase design

Design **deep modules**: a lot of behaviour behind a small interface, at a clean seam, testable through that interface.

## Terms

Use these exactly.

- **Module**: anything with an interface and an implementation, at any scale: a function, a type, a package, a slice across tiers.
- **Interface**: everything a caller must know to use the module correctly: signatures, invariants, ordering, error modes, configuration, performance.
- **Implementation**: the code inside a module.
- **Depth**: behaviour a caller can exercise per unit of interface they must learn. Deep: large behaviour, small interface. Shallow: the interface is nearly as complex as the implementation.
- **Seam**: the place where a module's interface lives and behaviour can be altered without editing there.
- **Adapter**: a concrete thing that fills a seam.
- **Leverage**: what callers gain from depth. **Locality**: what maintainers gain: change, bugs and knowledge concentrate in one place.

## Principles

- **Deletion test**: imagine deleting the module. If complexity vanishes, it was a pass-through; if it reappears across callers, it earns its keep.
- **The interface is the test surface.** Callers and tests cross the same seam; wanting to test past the interface means the module is the wrong shape.
- **One adapter is a hypothetical seam; two adapters make a real one.** Add a seam only where something varies.
- **Accept dependencies, return results.** Pass collaborators in and return values instead of mutating shared state; both make a module testable at its interface.

When designing an interface, ask: can it have fewer operations, simpler parameters, more hidden inside? For a hard choice, sketch two or three radically different interfaces and compare them on depth, locality and seam placement before picking one; record the choice as a Decision when it is hard to reverse.
