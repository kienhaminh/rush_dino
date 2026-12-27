# Selected Rust API Guidelines

These entries adapt the Beautiful Rust digest of the Rust API Guidelines for
reviewing shared interfaces. Check each rule against the actual callers.
The identifiers refer to the original Rust API Guidelines.

## Conversion and iteration

- **C-CONV** indicates the cost and ownership of a conversion.

  | Prefix | Expected behavior |
  | --- | --- |
  | `as_` | Return a cheap borrowed view |
  | `to_` | Perform work such as allocation or validation |
  | `into_` | Consume the value and transfer ownership |

  Use `as_mut_slice` for a mutable view and `into_inner` to extract an owned value.
- **C-CONV-TRAITS** favors `From` for lossless conversions and `TryFrom` for
  fallible ones. They provide the corresponding `Into` and `TryInto` implementations.
- **C-ITER** covers iteration by shared borrow, mutable borrow and value.
  Use descriptive names like `bytes` and `chars` when multiple views make sense.
- **C-ITER-TY** pairs an iterator type with the method that produces it, such
  as `Keys` for `keys`.
- **C-COLLECT** recommends `FromIterator<T>` and `Extend<T>` for collections
  that should compose with `collect`, `partition` and `unzip`.

## Ownership and type safety

- **C-CALLER-CONTROL** matches parameter ownership to the operation. Take a
  value when storing it. Borrow when inspecting it or mutating it in place.
- **C-NEWTYPE** gives distinct types to quantities like frames and microseconds
  that share a representation but cannot be substituted for one another.
- **C-CUSTOM-TYPE** replaces ambiguous positional flags with domain types.
  At a call site, `Mode::Preview` makes the effect of an argument explicit.
- **C-STRUCT-PRIVATE** keeps the representation private when the type maintains
  invariants. Public fields can be suitable for plain data.
- **C-STRUCT-BOUNDS** places trait bounds on the implementations that need
  them. Keep bounds on the type itself where its definition requires them,
  for example when referring to an associated type.

## Interoperability

- **C-SEND-SYNC** guides thread-safety checks. A compile-time assertion such
  as `fn assert_send<T: Send>() {}` with `assert_send::<MyType>()` can catch
  accidental regressions when callers move the type between threads.
- **C-GOOD-ERR** calls for a public library error that implements
  `std::error::Error`, meaningful `Display` and `Debug`, and appropriate
  thread-safety bounds. Preserve the source and redact sensitive values.
- **C-RW-VALUE** lets generic functions accept `R: Read` or `W: Write` by
  value. A caller retaining the handle can usually pass `&mut file`.
- **C-OBJECT** helps traits used as `dyn Trait` stay dyn-compatible. Generic
  methods and methods returning `Self` can often be restricted to concrete
  implementors with `where Self: Sized`.
- **C-DEREF** reserves deref coercion for pointer-like behavior. Consider
  which methods become accessible through the wrapper.

## Errors and documentation

- **C-FAILURE** documents failure conditions under `# Errors`, reachable
  panics under `# Panics` and caller obligations under `# Safety`.
- **C-DTOR-FAIL** keeps destructors infallible. Provide an explicit operation
  like `close(self) -> Result<…>` when callers need to handle failure.
- **C-DTOR-BLOCK** keeps blocking shutdown work out of destructors. Offer a
  separate teardown method when necessary.
- **C-LINK** uses rustdoc links such as `` [`Type`] `` to point at related items.
- **C-QUESTION-MARK** uses `?` in fallible examples so readers can reuse the
  error path. Hide setup in doctests with `#` lines.
