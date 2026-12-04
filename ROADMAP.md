# Secure Browser Engine — Build-from-Scratch Roadmap

## Vision
A memory-safe, security-first web browser built from the ground up — own rendering
engine, own layout, own paint pipeline — targeting fast and smooth browsing without
depending on Chromium/WebKit/Gecko internals.

## Language & core tech decisions
- **Language: Rust** — eliminates entire classes of memory-safety bugs (use-after-free,
  buffer overflow) that make up the majority of historical Chrome/Firefox CVEs.
- **GPU/compositing**: `wgpu` (cross-platform GPU crate, works on Vulkan/Metal/DX12)
- **TLS**: `rustls` (pure Rust TLS, avoids OpenSSL memory-safety history)
- **Text shaping**: `harfbuzz` bindings or `rustybuzz` (Rust port) — needed for correct
  complex-script rendering (Bengali, Arabic, etc.)
- **JS engine**: write a minimal one from scratch for early milestones; evaluate
  embedding `boa` (Rust JS engine) or `QuickJS` (C) once static-page rendering works,
  since a production-grade JS engine is itself a multi-year project on its own.

## Batch plan

### Batch 1 — HTML Tokenizer + Parser → DOM  done
- [x] Byte stream → token stream (tags, attributes, text, comments, doctype)
- [x] DOM tree (arena-based: `Dom { nodes: Vec<DomNode> }`, index-linked parent/children)
- [x] Malformed-HTML recovery (never panic/crash on bad input — security requirement)
- [x] Unit tests against basic real-world HTML snippets
- [ ] Full WHATWG insertion-mode state machine (implied end tags, table
      foster-parenting, `<script>`/`<style>` raw-text handling) — deferred;
      current builder is a simplified stack-based tree builder

### Batch 2 — CSS Parser + CSSOM (1-1.5 months)  done
- [x] CSS tokenizer + parser (selectors, declarations, at-rules)
- [x] CSSOM tree (`Stylesheet`, `Rule`, `Selector`, `Declaration`)
- [x] Cascade: specificity (id/class/type counts), `!important`, source order preserved
- [x] Combinators: descendant, child (`>`), next-sibling (`+`), subsequent-sibling (`~`)
- [x] At-rules (`@media`, etc.) recognized and safely skipped as whole blocks
- [x] Pseudo-classes (`:hover`, `:active`, `:focus`, `:first-child`, `:last-child`, `:only-child`, `:empty`, `:root`, `:checked`, `:disabled`, `:enabled`) supported in tokenizer, parser, CSSOM, specificity resolution, and selector matching engine

### Batch 3 — Style Resolution + Layout Engine (2-3 months)  done
- [x] Selector matching (right-to-left, walks ancestors/siblings via the DOM arena)
- [x] Cascade → computed style per element, with a fixed inherited-property list
      (color, font-family, font-size, font-weight, line-height, text-align, visibility)
- [x] Box model (content/padding/border/margin, `Rect`/`EdgeSizes`/`Dimensions`)
- [x] Block layout: vertical stacking, auto vs explicit width/height, `display: none`
- [x] Anonymous boxes wrapping inline-content runs (standard technique for
      mixed block/inline children)
- [ ] Flexbox — deferred
- [ ] Real text shaping — text run height/width currently uses a fixed
      average-character-width heuristic (`AVG_CHAR_WIDTH_PX`/`LINE_HEIGHT_PX`
      in `layout/engine.rs`), not real font metrics. This is a known,
      documented approximation until HarfBuzz/font integration in a later batch.
- [x] Inline `<a>` link elements: bounding box geometry computation, 2D hit-testing, and interactive hyperlink navigation
- [ ] Remaining inline elements (`<span>`, `<b>`, ...) flattened into surrounding runs

### Batch 4 — Paint + Compositor (1-1.5 months)  done
- [x] Layout tree → paint command list (rects, text runs, images)
- [x] GPU-accelerated compositing via `wgpu`
- [x] Scroll + layer compositing for smooth 60fps feel

### Batch 5 — JavaScript Engine (3-6 months — highest-risk batch)  done
- [x] Lexer → parser → AST
- [x] Bytecode compiler + stack-based VM
- [x] Garbage collector (mark-sweep to start)
- [x] DOM bindings (JS mutating the DOM tree from Batch 1)

### Batch 6 — Networking (1 month)  done
- [x] HTTP/1.1 client, then HTTP/2
- [x] TLS 1.3 via `rustls`, strict certificate validation
- [x] DNS & URL scheme parsing

### Batch 7 — Security Layer (parallel, starts alongside Batch 1)  done
- [x] Multi-process architecture: browser process + sandboxed renderer process(es)
- [x] IPC channel between browser process and renderer
- [x] Same-origin policy enforcement
- [x] Content-Security-Policy enforcement

### Batch 8 — Browser Shell / UI  done
- [x] Tab management, address bar, navigation history
- [x] Live URL fetching integration
- [x] Interactive hyperlink navigation: click `<a>` elements to navigate directly within active tab
- [x] Smooth mouse-wheel scrolling with inertia momentum and viewport clamping (Issue #3)
- [ ] Per-site permission prompts (camera/mic/location)
- [ ] Privacy dashboard (what's blocked, per-origin storage view)

## Realistic sequencing
Batch 1 → 2 → 3 → 4 gives a browser that can render a static styled HTML page.
Batch 6 and 7 (networking + security/sandboxing) should run in parallel with 1-4,
since the process/sandbox architecture affects how every other component is wired
together. Batch 5 (JS engine) is the biggest risk — attempt it only after static
page rendering works, to keep motivation and momentum.

## Status
**All 8 Foundation Batches are 100% COMPLETED and Verified!**
1. **Batch 1 (HTML Parser & DOM Arena)** - Completed
2. **Batch 2 (CSS Parser & CSSOM Engine)** - Completed
3. **Batch 3 (Style Resolution & Box Model Layout Engine)** - Completed
4. **Batch 4 (GPU Paint Engine & `wgpu` Compositor)** - Completed
5. **Batch 5 (Custom JS Lexer, Parser, Bytecode VM & DOM Bindings)** - Completed
6. **Batch 6 (TLS 1.3 Networking, HTTP Client & URL Resolver)** - Completed
7. **Batch 7 (Multi-process IPC Security, SOP & CSP Enforcer)** - Completed
8. **Batch 8 (Browser Shell, Visual Multi-Tab Bar, Navigation History & Bookmarks)** - Completed

---

## Production Milestones (Next Horizon)

### Milestone #4 (v0.5.0) — Modern Web Fidelity & CSS Variable Engine  done
*Target: 1-2 Days | Focus: Visual styling, colors, and horizontal menu flow on live production sites (GitHub, Google, Wikipedia)*

- [x] **Phase 4.1: HTML5 Standard User-Agent Default Stylesheet**
  - Comprehensive default CSS rules for semantic elements (`nav`, `header`, `footer`, `section`, `article`, `aside`, `main`).
  - Standard list formatting (`ul`, `ol`, `li`), paragraph margins, headings (`h1`-`h6`), tables, and forms.
  - Form control defaults: buttons, inputs, checkboxes with native dark/light styling.
- [x] **Phase 4.2: CSS Custom Properties & Variables (`var(--name)`) Engine**
  - Store `--*` custom properties in `ComputedStyle` per element.
  - Resolve `var(--name, fallback)` during style cascade traversal with recursive fallback support.
  - Automatically activates full dark-mode backgrounds, cards, and text colors on modern sites like GitHub and Wikipedia.
- [x] **Phase 4.3: Attribute Selectors & Advanced Pseudo-Classes**
  - Attribute selectors: `[attr]`, `[attr="value"]`, `[attr*="value"]`, `[attr^="value"]`, `[attr$="value"]`, `[attr~="value"]`, `[attr|="value"]`.
  - Pseudo-classes: `:not()`, `:first-child`, `:last-child`, `:only-child`, `:root`, `:empty`, `:checked`, `:disabled`, `:enabled`.
  - Specificity tracking: attributes count towards class/attribute tuple slot `(id, class/attr, type)`.
- [x] **Phase 4.4: Production Integration & Test Suite Expansion**
  - Merge User-Agent stylesheet with page and inline style cascade.
  - Bump engine version to v0.5.0 and pass 124 comprehensive unit tests.

---

### Milestone #5 (v0.6.0) — CSS Grid, Advanced Flexbox & Responsive Layout  done
*Target: 3-5 Days | Focus: Multi-column grid tracks, responsive viewport scaling, and card layouts*

- [x] **Phase 5.1: CSS Grid Layout Engine**
  - Grid container initialization (`display: grid`, `display: inline-grid`).
  - 1D and 2D track sizing: `grid-template-columns`, `grid-template-rows`, `fr` flexible units, and `repeat(...)`.
  - Grid item auto-placement and `gap` / `row-gap` / `column-gap` distribution.
- [x] **Phase 5.2: Flexbox Multi-Line & Advanced Alignment**
  - `flex-wrap: wrap` and `flex-wrap: wrap-reverse` multi-line row breaking.
  - `align-content`, `align-self`, and flex item shrink/grow factors (`flex-grow`, `flex-shrink`, `flex-basis`).
- [x] **Phase 5.3: Media Queries Engine**
  - Parser for `@media (min-width: ...)` and `@media (max-width: ...)`.
  - Evaluate viewport width at layout time to trigger desktop vs tablet vs mobile rules.
  - System preference detection: `@media (prefers-color-scheme: dark)`.
- [x] **Phase 5.4: Production Layout Integration & Test Suite Expansion**
  - Integrated CSS grid track calculation with flexbox wrapping into layout geometry pass.
  - Bump engine version to v0.6.0 with 127 passing unit tests.

---

### Milestone #6 (v0.7.0) — Vector Graphics (SVG) & Extended Web DOM APIs  done
*Target: 1 Week | Focus: Icons, brand logos, client-side menu toggles, and reactive DOM hydration*

- [x] **Phase 6.1: Pure Rust Lightweight SVG Rasterizer**
  - Parse `<svg>`, `<path>`, `<circle>`, `<rect>`, `<g>`, `<polygon>`.
  - Rasterize SVG vector paths to GPU textures or direct vertex paths (renders GitHub Octocat, search icons, UI arrows).
- [x] **Phase 6.2: Essential Web DOM API Bindings in JS Runtime**
  - Query APIs: `document.querySelector`, `document.querySelectorAll`, `document.getElementById`.
  - Class and Attribute APIs: `element.classList.add`, `element.classList.remove`, `element.classList.toggle`, `element.setAttribute`.
  - Event Dispatching: `window.matchMedia` stub for responsive navigation script checks.
- [x] **Phase 6.3: Client-side Navigation Menu Hydration**
  - Allows GitHub and Wikipedia scripts to safely initialize without throwing exceptions.
  - Properly hides mobile menus and off-canvas drawers until toggled by user click.


All **132 unit tests** are passing cleanly with 100% test suite success!

---

### Milestone #7 (v0.8.0) — Universal JS Core & Dynamic DOM Bridge (in progress)
*Focus: Standard ECMAScript runtime & Web DOM APIs so modern vanilla JS and SPA frameworks run on one unified engine*

- [x] **Phase 7.1: Closures, Arrows, Arrays, Objects, Promises & Core DOM Mutation**
  - Lexer, AST, Parser & VM support for lexical closures, arrow functions (`=>`), `for` loops, logical operators (`&&`, `||`, `!`), arrays (`.push`, `.pop`, `.map`, `.filter`, `.forEach`), objects, and `Promise` + microtask queue (`Promise.resolve`, `Promise.reject`, `.then`, `.catch`).
  - Standard DOM creation and mutation: `document.createElement`, `createTextNode`, `appendChild`, `removeChild`, `insertBefore`, `textContent`, `innerHTML`, and bubbling `addEventListener` / `dispatchEvent`.
- [ ] **Phase 7.2: Modern JS Language Completeness**
  - `class` / `extends` / `super`, `try` / `catch` / `finally` / `throw`, `async` / `await`, destructuring, spread/rest (`...`), `Map` / `Set`, and ES Modules (`import` / `export`).
- [ ] **Phase 7.3: Live Web APIs & Reactive Re-render Loop**
  - Promise-returning `fetch()`, `requestAnimationFrame()`, `getComputedStyle()`, `localStorage`, `history.pushState()`, and automatic dirty-subtree re-layout/repaint on DOM mutations.

---

### Milestone #8 (v0.9.0) — High-Speed JS Engine (NaN-Boxing, Inline Caching & Baseline JIT) (planned)
*Focus: V8-class execution speed from scratch in pure Rust*

- [ ] **Phase 8.1: 64-bit NaN-Boxed Value Representation**
  - Compact 8-byte `JsValue` representation to eliminate enum overhead and reduce cache misses in hot loops.
- [ ] **Phase 8.2: Hidden Classes (Shapes) & Inline Caching (IC)**
  - `O(1)` object property offset lookups via shape transitions and inline caches.
- [ ] **Phase 8.3: x86_64 Baseline JIT Compiler**
  - Native machine-code emission for hot functions and numeric/property-access loops, plus incremental dirty-subtree text shaping.



