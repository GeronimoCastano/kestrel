# Mathematics in Kestrel

Kestrel has two layers for mathematics.

The **runtime layer** computes with natural numbers, integers, reals, complex
numbers, sets, functions, vectors and matrices. The standard modules in the
table below supply the names, and native code runs them.

The **proof layer** checks theorems about natural numbers, integers, booleans,
enums and type variables. The checker erases proofs before code generation. A
`by { ... }` block contains a tactic script; an unmarked `{ ... }` block still
holds an explicit proof term.

```kestrel
function add(a : Nat, b : Nat) : Nat = match a {
    Zero    => b,
    Succ(k) => Succ(add(k, b)),
}

theorem addZeroR(n : Nat) : add(n, Zero) = n by {
    induction n {
        Zero       => { rfl }
        Succ(k) ih => { simp [ih] }
    }
}
```

## Proof syntax

`by { ... }` opens a tactic block before the term. It keeps every existing term
proof valid, and it separates tactic parsing from ordinary expression parsing,
so a name such as `rfl` or `simp` never becomes a keyword outside a proof. The
parser pays one token of lookahead.

`forall n : Nat, P` and `exists n : Nat, P` quantify. The spelling matches the
rest of Kestrel's `name : Type` notation, and the parenthesized
`forall (n : Nat), P` also parses. A quantifier acts only inside a theorem
statement, where a value cannot start a term.

In the editor, a view beside the code shows the goals, the hypotheses, errors
and completion. It redraws after a short debounce, so a burst of typing costs
one checker request; the compiler does the checking.

## Logic

Statements combine:

```text
P and Q          P or Q          not P
P -> Q           forall n : Nat, P          exists n : Nat, P
true             false
x = y            a < b            bool expressions
```

`->` is right-associative and binds looser than `and` and `or`. A quantifier
body extends as far right as possible. The kernel supports `Nat`, `Int`, `Bool`,
enum types and the theorem's own type variables as quantified types.

Proof terms for the connectives:

| Goal | Term |
|---|---|
| `P and Q` | `(p, q)` |
| `P or Q` | `Left(p)` or `Right(q)` |
| `not P` | `h => proof of false` |
| `P -> Q` | `h => proof of Q` |
| `forall n : Nat, P` | `n => proof of P` |
| `exists n : Nat, P` | `exists(witness, proof)` |
| `true` | `decide` |

Statements and proofs may name only pure functions that the kernel can unfold.
Everything else is a test, not a theorem.

## Sets and subsets

Proof-level sets use the existing type `Set[U]`, where `U` is a type variable.
A theorem parameter can be a set:

```kestrel
theorem subsetRefl[U](A : Set[U]) : A ⊆ A by {
    intro x
    intro h
    exact h
}
```

`x ∈ A` is a proposition. `A ⊆ B` is stored and printed as written. A tactic
that needs the definition unfolds it to
`forall x : U, x ∈ A -> x ∈ B`, so `intro`, `apply`, `have` and `exact` work
as they do for any quantified implication. The proof state keeps the surface
form `A ⊆ B`.

```kestrel
theorem subsetTrans[U](A : Set[U], B : Set[U], C : Set[U],
                      h1 : A ⊆ B, h2 : B ⊆ C) : A ⊆ C by {
    intro x
    intro h3
    have h4 := h1(h3)
    exact h2(h4)
}
```

Consecutive parameters of one type may share the annotation:
`theorem setPair(x y : U, A : Set[U], hx : x ∈ A, hy : y ∈ A)`. This is
sugar for writing `x : U, y : U` separately.

The theorem parameter list accepts hypotheses, not only data parameters. In the
example above `h1` and `h2` are proof parameters; they are checked as assumptions
and do not appear in citations, which supply only `A`, `B` and `C`.

### Union, intersection and complement

`A ∪ B`, `A ∩ B` and `Aᶜ` are sets. Membership is stored and printed as
written. When a tactic needs the outer definition, it unfolds one step:

- `x ∈ A ∪ B` becomes `x ∈ A or x ∈ B`.
- `x ∈ A ∩ B` becomes `x ∈ A and x ∈ B`.
- `x ∈ Aᶜ` becomes `not (x ∈ A)`.
- `x ∉ A` is `not (x ∈ A)`.

The usual logical tactics therefore work directly: `left`/`right` for a union,
`constructor` for an intersection, and `intro` for a complement. The children
stay in their written form, so a goal does not grow until the proof needs it.

```kestrel
theorem memUnion[U](x : U, A : Set[U], B : Set[U], h : x ∈ A) : x ∈ A ∪ B by {
    left
    exact h
}

theorem memCompl[U](A : Set[U], x : U) : x ∈ Aᶜ ↔ x ∉ A by {
    rfl
}
```

`ext` proves a set equality by extensionality: it replaces `A = B` with the two
goals `A ⊆ B` and `B ⊆ A`. `ext x` leaves one goal instead, `x ∈ A ↔ x ∈ B`, and proves
two functions equal at a point: `f(x) = g(x)`. `byContra h` is the classical rule: to prove `P`,
it assumes `h : not P` and changes the goal to `false`. It is needed for results such as `Aᶜᶜ = A` and
the De Morgan law for intersection. `pushNeg` rewrites negations inward when
that is more convenient, for example `not (not (x ∈ A))` becomes `x ∈ A`.

```kestrel
theorem complCompl[U](A : Set[U]) : Aᶜᶜ = A by {
    ext
    intro x h
    byContra hx
    exact h(hx)
    intro x hx
    intro h
    exact h(hx)
}
```

`testdata/language/sets.kes` reproduces the six levels of the Subset world in Velleman's
Set Theory Game. `kestrel game` serves them as a **Sets** world with the same
goal display. Membership here is a proof relation over an abstract set. It is
unrelated to the runtime hash set's `contains`, which remains a computation.

### Family sets, set-builder and finite sets

A family is a set of sets. `⋃₀ F` is its union and `⋂₀ F` its intersection;
`\union0` and `\inter0` are the keyboard spellings. The operator expects
`F : Set[Set[U]]` and produces a `Set[U]`:

```kestrel
theorem familyUnionIntro[U](F : Set[Set[U]], A : Set[U], hF : A ∈ F,
                            x : U, hx : x ∈ A) : x ∈ ⋃₀ F by {
    exists A
    constructor
    exact hF
    exact hx
}
```

A set can also be written from a predicate or listed directly. The builder
`{x : U | P}` holds the values that satisfy `P`; the finite forms are `{a}`,
`{a, b}` and the empty set `∅` (`\empty` or `\emptyset`). The empty set takes its universe
from the expected type, as in `x ∈ ∅`.

Membership is stored and printed as written, and a tactic that needs the
definition unfolds one step:

- `x ∈ ⋃₀ F` becomes `exists A : Set[U], A ∈ F and x ∈ A`.
- `x ∈ ⋂₀ F` becomes `forall A : Set[U], A ∈ F -> x ∈ A`.
- `x ∈ {y : U | P}` becomes `P` with `y` replaced by `x`.
- `x ∈ {a}` becomes `x = a`; `x ∈ {a, b}` becomes `x = a or x = b`; and
  `x ∈ ∅` becomes `false`.

`intro`, `cases`, `exists`, `constructor`, `left`, `right`, `apply`, `simp`
and `rw` therefore work on families exactly as they do on the logical forms
above. `ext` also proves an equality of families. Quantifiers may bind over sets:
`forall A : Set[U], P` and `exists A : Set[U], P` check, including
`Set[Set[U]]`.

```kestrel
theorem familyInterSubset[U](F : Set[Set[U]], A : Set[U], hF : A ∈ F) :
        ⋂₀ F ⊆ A by {
    intro x
    intro hx
    apply hx
    exact hF
}

theorem builderSingleton[U](a : U) : {x : U | x = a} = {a} by {
    ext
    intro x
    intro h
    exact h
    intro x
    intro h
    exact h
}
```

[families.kes](testdata/language/families.kes) proves the monotonicity and
pair laws, one De Morgan law for families, and the singleton theorem.

### Code values in sets

A set is not a separate mathematical universe. A class value can be an element,
and a class type can be the universe of a set:

```kestrel
class Dog {
    public final name : String
    new(name : String) { this.name = name }
}

theorem dogInSet(d : Dog, A : Set[Dog], h : d ∈ A) : d ∈ A by {
    exact h
}
```

The kernel treats a class value as an opaque element. It checks membership and
subset, but it does not inspect the object's fields or call its methods. A
generic theorem such as `A ⊆ A` works at `Set[Dog]` without a separate proof.
[classsets.kes](testdata/language/classsets.kes) is the runnable version.

### `sorry`

`sorry` closes any goal and emits `W_PROOF_SORRY`. It is useful for a proof
skeleton:

```kestrel
theorem sketch(n : Nat) : n = Zero by {
    sorry
}
```

A theorem that uses `sorry` is admitted. It can be cited while drafting, and
a theorem that cites it also becomes admitted, but no function may `requires`
an admitted theorem. The checker still exits successfully, so a sketch can sit
in a file while you fill it in. The proof-state view marks an admitted proof
with a `sorry` badge instead of `proved`.

## Typing math without a symbol keyboard

Membership and subset have no word spellings. Write the backslash form or paste
the glyph:

```kestrel
theorem a[U](x : U, A : Set[U]) : x ∈ A -> x ∈ A by { intro h; exact h }
theorem b[U](x : U, A : Set[U]) : x \in A -> x \in A by { intro h; exact h }
```

`\in` and `\subseteq` are the portable spellings for `∈` and `⊆`. The goal
view always prints the Unicode form. `forall` and `exists` keep their word forms
because they are language keywords, and `forall` and `\forall` mean the same
binder. The arrow can be written `->` or `\to`. Comparisons accept `>=` or
`\ge`, `<=` or `\le`, and `!=` or `\ne` in proof statements.

The VS Code extension expands a backslash name when you type a space:
`x \in A` becomes `x ∈ A`. Turn `kestrel.expandSymbols` off to keep the
backslash spelling. The parser accepts either form, so an editor without the
extension still works.

Immutable classes and records with readable constructors support field and pure
method expressions in theorems, with no extra marker. Subclass overrides of a
method used by a theorem are refused across the whole checked program. The same
reading applies to theorem citations, simplification and executable proof
arguments; see `testdata/language/classtheorems.kes`.

An object equals the object made of its fields, so two objects are equal when their
fields are. `algebra` compares objects of a class that has `Field` or `CommutativeRing`,
and `arith` uses an equation between objects as one equation for each field:

```kestrel
class Pair {
    public final a : Int
    public final b : Int
    new(a : Int, b : Int) { this.a = a; this.b = b }
    public function swap() : Pair = Pair(this.b, this.a)
}

theorem whole(p : Pair) : p = Pair(p.a, p.b) by { rfl }
theorem twice(p : Pair) : p.swap().swap() = p by { rfl }
theorem parts(p q : Pair, h : p = q.swap()) : p.a + p.b = q.a + q.b by { arith }
```

A generic class can prove the laws of a trait for each type that fits its parameter.
`Complex[K]` in [mathlib/complex.kes](mathlib/complex.kes) has `Field` for each ordered
field `K`.

A class value can be an element of a proof-level set;
[classsets.kes](testdata/language/classsets.kes) proves a membership fact about
`Dog` objects.

## Operator aliases

An operator declaration maps a spelling to a function. It needs no proof:

```kestrel
function add(a : Nat, b : Nat) : Nat = a + b

infixl 10 "⊕" as \oplus = add

theorem twoPlusThree() : 2 ⊕ 3 = 2 \oplus 3 by {
    rfl
}
```

`infixl` and `infixr` choose associativity. The number is the binding power,
from 1 (loosest) to 13 (tightest), matching the compiler's operator table. A
use becomes an ordinary call to `add`, so the checker and kernel typecheck it
like any other call. The declaration is file-local in this version; imported
operator tables are not visible to an importing file yet.

The supported declaration forms are:

| Form | Grouping |
|---|---|
| `infixl 10 "⊕" = add` | `a ⊕ b ⊕ c` means `(a ⊕ b) ⊕ c` |
| `infixr 10 "⊕" = add` | `a ⊕ b ⊕ c` means `a ⊕ (b ⊕ c)` |
| `infix 10 "⊕" = add` | Left grouping; chaining is accepted for now |

`testdata/language/operators.kes` is the runnable version.

## Rewriting `add(a, b)` to `a + b`

A checked `@simp` theorem is a rewrite rule, which is the metaprogramming hook
for a function such as `add`:

```kestrel
@simp
theorem addEq(a : Nat, b : Nat) : add(a, b) = a + b by {
    induction a {
        Zero       => { rfl }
        Succ(k) ih => { simp [ih] }
    }
}

theorem auto(n : Nat, m : Nat) : add(n, m) = n + m by {
    simp
}
```

The kernel normalizes built-in natural addition and multiplication by the same
structural steps as `Zero` and `Succ`, so the induction proof goes through.
Once `addEq` is marked `@simp`, plain `simp` rewrites `add(a, b)` everywhere. A
rule with assumptions is applied only where those assumptions hold.

In a proof, `Int` is the integers and `Nat` the natural numbers, so neither
theorem needs an overflow bound, and `2 ** 100 > 2 ** 99` is a statement like
any other. Only a Nat subtraction below `Zero` and a
division by zero stay undefined and need an assumption. The 64-bit limits come
back in one place: a function that requires a theorem passes its facts to
run-time code, so its callers must establish that theorem's assumptions.

The same mechanism works for any checked equation. Mark it `@simp` to add it to
the default rule set, or cite it as `simp [name]` for one proof. Put `←` before
a rule to use it from right to left: `rw [← h]` turns `x ∈ A` into `x ∈ s`
when `h : s = A`, and `simp [← h]` does the same inside the simplifier.
`testdata/language/rewrite.kes` is the runnable version.

## What checks a proof

Tactics, `simp`, `smt` and Z3 search for a proof. A separate kernel decides: it
is a small part of the compiler that knows equality, implication and `forall`,
and each theorem has to give it a complete list of steps. A mistake in a tactic
can lose a proof. It cannot make a false statement pass.

`kestrel check --trusted FILE` lists each theorem that rests on something else:

| Reason | Meaning |
|---|---|
| `axiom`, `sorry` | The proof uses a statement nobody proved. |
| `smt (unchecked solver result)` | Z3 answered, and the built-in arithmetic did not find a proof of its own. |
| `not checked by the proof kernel (...)` | The proof uses a form the kernel cannot state yet, such as an enum with no cases. |

A theorem that cites one of these is listed too.

## Axioms and examples

`example` is an unnamed theorem. The checker proves it and forgets it:

```kestrel
example[U](A : Set[U]) : A ⊆ A by {
    intro x
    intro h
    exact h
}
```

An example cannot be cited, so it does not add a name to the environment.
`example` and `axiom` are reserved words now.

`axiom` is a named statement accepted without proof:

```kestrel
axiom allSetsInhabited[U](A : Set[U]) : ∃ x : U, x ∈ A

theorem useAxiom[U](A : Set[U]) : ∃ x : U, x ∈ A by {
    exact allSetsInhabited(A)
}
```

The checker reports `W_PROOF_AXIOM`. An axiom is admitted, like a theorem
proved with `sorry`, so a function cannot use it to remove a run-time check.
[axioms.kes](testdata/language/axioms.kes) has both forms.

## Tactics

A tactic acts on the first goal. Branches and `{ ... }` bullets keep the order
Lean users expect.

| Tactic | Effect |
|---|---|
| `intro h` | Introduces a `forall` variable, an implication premise or a `not` premise. |
| `intros` | Repeats `intro` with generated names until the goal is not a quantifier or implication. |
| `exact p` | Closes the goal with the proof term `p`, checked by the kernel. `p` may be a projection such as `h.left`. |
| `assumption` | Closes the goal with a hypothesis of the same proposition. |
| `apply thm` / `apply h` | Matches a theorem's conclusion against the goal and makes its premises new goals. Arguments may be explicit: `apply addZeroR(n)`. An argument that the goal does not show comes from the assumptions when only one fits. The premises become goals in the order in which the theorem lists them. |
| `ext` | Proves a set equality `A = B` through the two subset goals `A ⊆ B` and `B ⊆ A`. |
| `ext x` | Proves that two functions are equal by comparing `f(x)` with `g(x)`, and a set equality by `x ∈ A ↔ x ∈ B`. Write one name for each argument: `ext a b`. |
| `byContra h` | Classical proof by contradiction: assumes `h : not P` and changes the goal `P` to `false`. |
| `pushNeg` | Pushes negations inward: `not (not P)` becomes `P`, `not (P and Q)` becomes `not P or not Q`, `not (P or Q)` becomes `not P and not Q`, and negations move through `->`, `forall` and `exists`. |
| `constructor` | Splits `P and Q` into two goals, or `P ↔ Q` into the two implications; closes `true`. A Bool `a && b` splits in the same way, also behind a function, and `a \|\| b` works with `left`, `right` and `cases`. |
| `left` / `right` | Proves one side of `P or Q`. |
| `exists w` | Proves `exists x, P` with the witness `w`. |
| `byCases h : c` | Splits the proof on a Bool condition: `h : c = true` in the first goal, `h : c = false` in the second. The condition must have a value. With a proposition, as in `byCases h : a <= b` over `Real`, the cases are `h : P` and `h : not P`. |
| `cases h` | Splits an `and`, `or`, `iff` or `exists` hypothesis. The new names come from the split fact: `cases h3` on an `and` adds `h3l` and `h3r`; `or` gives two goals, one with `h3l` and one with `h3r`; `iff` adds `h3mp` and `h3mpr`; `exists` adds `h3w`. `cases h` still gives `hl`, `hr`, `hmp`/`hmpr` and `hw`. |
| `cases h { Left(hp) => { ... } Right(hq) => { ... } }` | Proves both sides of an `or`, each with its own name for what holds. |
| `cases h : f(x) { None => { ... } Some(v) => { ... } }` | Splits the value `f(x)`. In each case `h` says what the value equals, such as `h : f(x) = Some(v)`. |
| `let (a, b) := h` | Names the two sides of an `and` or an `iff`. For an `exists`, `let (k, hk) := h` names a value `k` that works and the fact `hk` about it. Tuples nest, a longer one takes more parts, as in `let (k, hp, hq) := h`, and `_` skips a part. |
| `cases n { ... }` | Splits a `Nat` or enum into one tactic block per constructor. |
| `induction n { ... }` | Splits a value and adds one hypothesis per direct recursive field. Write `Succ(k) ih => { ... }` or `Add(a, b) iha ihb => { ... }`. |
| `induction n generalizing m { ... }` | Lets `ih` hold for every `m`. Each case starts with `intro m`. |
| `strongInduction n { ... }` | Induction on a Nat whose `ih` holds for every smaller value: `ih(k, p)`, where `p` proves that `k` is smaller. |
| `calc a = b := p` | Chains steps, one line for each. A later line starts with `_`, as in `_ <= c := q`. Steps may mix `=`, `<` and `<=` (or `>` and `>=`), and the goal must follow from the whole chain. A chain of `iff` steps proves an `iff`. |
| `simp` / `simp [rules]` | Rewrites with `@simp` theorems, named theorems, local equalities and `↔` facts, then closes the goal. It handles equality goals and logical goals, and closes by a hypothesis when the rewritten goal matches one. A rule written `← h` is used from right to left. |
| `rw [rules]` | Rewrites the goal with equalities and `↔` facts, without requiring it to close. A rule written `← h` is used from right to left. |
| `rw [rules] at k` | Rewrites the assumption `k` instead of the goal. `at k, l` rewrites several. `simp` and `pushNeg` take `at k` too. |
| `rw [f]` | Opens the first call of the function `f`, also at `k + 1`. `rw [f, f]` opens two. |
| `have h := p` | Adds a checked local proof and infers its statement from `p`. |
| `have h : P := p` | Adds a checked local proof with an explicit statement. |
| `have h : P by { ... }` | Proves `P` in a nested script and adds it as a hypothesis. |
| `symm` | Swaps an equality goal. |
| `trans m` | Replaces `a = c` with `a = m` and `m = c`. |
| `exfalso` | Replaces the goal with `false`, keeping the hypotheses. |
| `contradiction` | Closes a goal from a false hypothesis, from two hypotheses `P` and `not P`, or from an equation between different constructors. |
| `rfl` | Closes an equality or an iff whose sides reduce to the same term. A sum with a written number counts, so `k + 1` and `Succ(k)` are the same term. |
| `decide` | Computes a closed proposition. |
| `trivial` | Tries reflexivity, `true`, a hypothesis and structural conjunction/disjunction. |
| `algebra` / `algebra [h]` | Proves an equation that follows from the laws of `+`, `-` and `*`, such as `(a + b) * (a + b) = a * a + 2 * a * b + b * b`. It uses an assumption only when you name it. In a type that proves the laws of `Field` it also divides, and `algebra [h]` with `h : b != 0` cancels `b`. It proves equations between vectors of a `VectorSpace`. |
| `arith` / `arith [h]` | Proves `=`, `<`, `<=`, `>`, `>=` and `false` about Nat and Int from the assumptions. It also proves them for a type that proves the laws of `OrderedField`, such as `Real`, with `/` and `abs()`. |
| `auto` / `auto [thm]` | Looks for a short proof: it opens the goal and the facts, applies assumptions and the theorems you name, tries `arith` and `simp`, and splits on an `if` that the goal waits for. `auto?` prints the steps it found, and the editor can write them in place. |
| `smt` | Proves a goal about whole numbers from the assumptions: `+`, `-`, `*`, `/`, `%`, comparisons, Bool logic and `if`. The proof kernel checks its answer. Z3 is asked only when the built-in arithmetic does not find a proof, and `kestrel check --trusted FILE` lists a result that rests on Z3 alone. It rejects a goal with a counterexample and a Nat subtraction that may go below zero. |
| `sorry` | Closes the goal with an admitted proof and a warning. |
| `skip` | Does nothing. |
| `done` | Fails unless every goal is closed. |
| `repeat { ... }` | Repeats a block until it fails, makes no progress or closes every goal. The first round must work. |
| `try { ... }` | Runs a block once and restores the state if it fails. |
| `{ ... }` | A bullet: runs the block on the current goal. |

The proof must close every goal. An unfinished script reports
`E_PROOF_INCOMPLETE` with the remaining target. A tactic used on the wrong shape
reports `E_PROOF_SHAPE`; a conclusion mismatch reports `E_PROOF_MISMATCH`.

### Proof constructors

An introduction rule builds a proof of a connective from proofs of its parts.
These terms apply one directly, without a `constructor` tactic:

| Term | Goal |
|---|---|
| `And(p, q)` | `P and Q` |
| `OrLeft(p)` / `OrRight(q)` | `P or Q` |
| `Iff(f, g)` | `P ↔ Q`, with `f : P -> Q` and `g : Q -> P` |
| `Exists(w, p)` | `exists x, P`, with witness `w` |
| `True` | `true` |

A constructor is a proof term, so it appears under `exact`, in a theorem body or
in a stated `have`:

```kestrel
theorem interIntro[U](x : U, A B : Set[U], h1 : x ∈ A, h2 : x ∈ B) : x ∈ A ∩ B {
    And(h1, h2)
}

theorem viaExact[U](x : U, A B : Set[U], h1 : x ∈ A, h2 : x ∈ B) : x ∈ A ∩ B by {
    exact And(h1, h2)
}
```

`have h := And(h1, h2)` infers the statement. `OrLeft`, `OrRight` and `exists`
need a stated type because the argument determines only one part of the
proposition; write `have h : x ∈ A ∪ B := OrLeft(h1)`. `Iff(f, g)` infers when
`f` and `g` are named proofs.

The old spellings stay: `(p, q)`, `Left(p)`, `Right(q)` and `exists(w, p)`.

Implication, `forall`, `not` and subset keep a lambda as their introduction
rule. `rfl` introduces an equality, and `false` has no introduction rule.

### Quantifier elimination

```kestrel
theorem fromExists(n : Nat) : (exists m : Nat, m = m) -> n = n by {
    intro h
    let (k, hk) := h     // k : Nat and hk : k = k
    rfl
}
```

`let` chooses the names. `cases h` does the same and invents them: on `exists`
it introduces a fresh witness. `cases` on `and` names its two
parts after the fact: `cases h` gives `hl` and `hr`, and `cases h3` gives `h3l`
and `h3r`. `cases` on `or` produces two goals, one with `<name>l` and one with `<name>r`.

### Conjunction projections

An `and` fact has two sides, and either one is a proof term on its own. No case
split is needed when the proof uses only one of them:

```kestrel
theorem leftOf(n : Nat) : n = n by {
    have h : n = n and n = n := (rfl, rfl)
    exact(h.left)          // h.right proves the other side
}
```

Projections chain, so `h.right.left` takes the left side of the conjunction on
the right. A theorem application projects the same way, as in `pair(n).left`.
The base unfolds one definitional step first: a membership in an intersection
is an `and`, so `h.left` on `h : x ∈ A ∩ B` proves `x ∈ A`.

```kestrel
theorem interLeft[U](x : U, A B : Set[U], h : x ∈ A ∩ B) : x ∈ A by {
    exact(h.left)
}
```

`apply(h.left)` treats a projected implication like a hypothesis, and
`h.left(x)` applies it to an argument. A disjunction has no recoverable side,
because `P or Q` does not say which side holds: `h.left` on an `or` reports
`E_PROOF_SHAPE`, and `cases h` stays the eliminator.

## Live goals in the editor

`kestrel serve` answers a `goals` request with the state at a UTF-16 offset in
the buffer:

```json
{"id":1,"op":"goals","path":"/work/nat.kes","text":"...","offset":123}
```

```json
{"id":1,"ok":true,"theorem":"addZeroR",
 "goals":[{"variables":[["k","Nat"]],
           "hypotheses":[["ih","add(k, 0) = k"]],
           "target":"add(Succ(k), 0) = Succ(k)"}],
 "error":null,"complete":false}
```

The same report is available from the command line:

```sh
kestrel goals FILE --line 8 --column 27
kestrel goals FILE --line 8 --column 27 --json
```

The line and column are one-based. The VS Code extension opens a **Kestrel Proof
State** view in the activity bar. Put the cursor in a theorem and the view shows
the variables, hypotheses and target for that point. A green `proved` badge
appears when the script closes every goal. The view escapes all compiler text
before rendering it.

### Typing while the proof is incomplete

The goal state stays visible while a tactic line is half written. An unknown
tactic, a missing argument, or an unclosed `by {` block reports an error beside
the goal instead of removing the panel. The compiler also keeps the last usable
proof state when a parse error prevents the header from being checked, and marks
it as stale.

### Case goals

`cases` and `induction` with branches create one goal per branch. The proof
state lists every branch under **Cases**, marks the branch under the cursor,
and shows that branch's goal underneath. Click a branch to move the cursor into
it. The compiler still checks every branch before the theorem passes.

`cases h` on an `and`, `or` or `exists` assumption without branch blocks puts
the resulting goals directly in the goal list.

## The game

`kestrel game` serves a browser game on `127.0.0.1:7878`. Each level is a real
Kestrel file with one proof hole; the browser sends the submitted script back to
the same kernel that checks a file. The page shows the live goal state, hints,
the level list and saved progress. It needs no network access and no build step.

```sh
cargo run -- game --port 7878
```

The levels cover reflexivity, conjunction, implication, symmetry, induction,
disjunction, existentials, universals, contradiction, case analysis and
rewriting. A **Sets** world adds the six Subset World levels: exact membership,
applying a subset proof, `have`, implication, reflexivity and transitivity.
Those six start with an empty proof so the goal is visible; the solved proofs
are in `testdata/language/sets.kes`. Use `sorry` only when you want to move on with a
sketch. `src/game.rs` holds them, and `src/game.html` is the client.

A game is a folder with `game.json`, `theory.kes` and one file for each level.
Put a `kestrel.project` file beside them, and the theory may import other files
of the game and the packages that the project file names. The server proves those
files when it starts, and a check after that takes about half a second.

## Standard modules

| Module | Contents |
|---|---|
| `std.nat` | Structural `plus` and `times`, with checked `plusZeroR`, `plusSuccR` and `timesZeroR`. |
| `std.list` | Facts about `xs[:i]`, `xs[i:]`, `xs[i]`, `length`, `sum`, `map`, `filter` and `+` of a List. |
| `std.func` | `identity`, `compose`, `constant`. |
| `std.algebra` | `Group` and `Ring` traits, a `Z2Group` instance, finite `Z/2Z`, and checked associativity, identity, inverse and distributivity laws. |
| `std.real` | The exact real numbers with their laws, the archimedean property and completeness. Proofs only. |
| `std.complex` | The existing double-precision complex class. |
| `std.numeric.linalg` | The existing dot, norms, solves, decompositions and matrix operations over `Tensor`. |
| `std.rat` | The exact fractions with their laws. They run, and a proof reads one as a `Real` where it expects one. |
| `std.math` | Scalar functions and the constants `PI`, `π` and `E`. |

`testdata/language/math.kes` exercises the first three modules together, with the methods of `Set`.

## Real numbers

`std.real` builds the real numbers from maps `Int -> Int`, with no axiom. `algebra`
and `arith` work on them, and a whole number in a proof is a `Real` where one is
expected. So is a `Rat` from `std.rat`.

A program computes with `double`, which has no exact laws. To state what a formula
means, write it once for any `Numeric` type. The program runs it on `double`, and
theorems speak of `Real`:

```kestrel
import std.algebra.{Numeric, sqrt}
import std.real.{Real}

function circleArea[T : Numeric](r : T) : T = π * r * r
function hypotenuse[T : Numeric](a b : T) : T = sqrt(a * a + b * b)

theorem area(r : Real) : circleArea(r) = π * r ** 2 by { algebra }

print(circleArea(2.0))      // 12.566370614359172
print(hypotenuse(3.0, 4.0)) // 5.0
```

A decimal takes the type around it as well. In `0.5 * x` it is the nearest `double` when the
program runs, and exactly `1 / 2` in a proof. `x ** n` takes a `Nat` as exponent.

The theorems say nothing about the rounding of `double`. `Real.sqrt()` has the facts
`rootExists`, `rootSquare` and `rootOnly`, and `piAbove` and `piAtMost` bound `π`.

A finite `double` holds one exact number, and `x.toReal()` names it. The proof has to know
`x.isFinite()`, because infinity and NaN hold none:

```kestrel
import std.real.{Real}

theorem swap(x : double, r : Real, h : x.isFinite()) : r + x.toReal() = x.toReal() + r by {
    algebra
}
```

`x + y`, `x < y` and `x == y` on a `double` stay outside proofs. They round, and `NaN == NaN`
is false.

```kestrel
import std.real.{Real}

theorem twice(x : Real) : 2 * x = x + x by { algebra }

theorem middle(a b : Real, h : a < b) : exists m : Real, a < m and m < b by {
    exists (a + b) / 2
    constructor
    arith
    arith
}

theorem triangle(a b : Real) : (a + b).abs() <= a.abs() + b.abs() by { arith }
```

[mathlib](mathlib/README.md) has limits, continuity and derivatives over `Real`, the mean
value theorem and the fundamental theorem of calculus. `trigonometry.kes` defines `sin` and
`cos` by their series, and `pi.kes` proves $\sin \pi = 0$. `geometry.kes` and
`probability.kes` use the same numbers:

```kestrel
import mathlib.geometry.{Point, middle, rightAngle, squared, thales}
import std.real.{Real}

theorem onCircle(a b c : Point, h : rightAngle(a, c, b)) :
    squared(c, middle(a, b)) = squared(a, middle(a, b)) by {
    let (there, back) := thales(a, b, c)
    exact there(h)
}
```

In a project of your own, use the package
[kesmath](https://github.com/GeronimoCastano/kesmath), which holds the same files:

```text
depends kesmath from "https://github.com/GeronimoCastano/kesmath.git" at "v0.1.0"
```

The import is then `import kesmath.geometry.{Point, middle, rightAngle, squared, thales}`.

[std.real](docs/std/real.md) lists the theorems that the module exports.

## Vectors

`VectorSpace[K]` in `std.algebra` lists the laws of vectors with numbers from `K`.
[mathlib](mathlib/README.md) builds on it: `linear.kes` has subspaces, linear maps, spans
and independent sets, `basis.kes` has bases and dimension, `matrix.kes` has matrices, and
`inner.kes` has inner products over `Complex[Real]`.

```kestrel
import mathlib.inner.{InnerProduct, cauchySchwarz, modulus, norm}
import std.algebra.{VectorSpace}
import std.real.{Real}

theorem mean[V : VectorSpace[Real]](a b : V) : a + 0.5 * (b - a) = 0.5 * (a + b) by { algebra }

theorem bound[V : InnerProduct](u v : V) : modulus(u.inner(v)) <= norm(u) * norm(v) by {
    exact cauchySchwarz(u, v)
}
```

`x * v` is `v.scale(x)`, in programs and in proofs. The number goes first, and a class of
vectors writes `scale` alone.

Two bases of one space have the same size:

```kestrel
import mathlib.basis.{basis, dimensionUnique}
import std.algebra.{Field, VectorSpace}

theorem size[K : Field, V : VectorSpace[K]](
    n : Nat,
    u v : Nat -> V,
    h : basis(3, u),
    k : basis(n, v),
) : n = 3 by { symm; exact dimensionUnique(3, n, u, v)(h, k) }
```

## Finding a theorem

`kestrel search` looks through `std`, the package in the working directory and the
packages it depends on. `--root FOLDER` names another package. Put the pattern in quotes:

```sh
kestrel search "a * (b + c) = _"       # a letter or _ stands for any term
kestrel search "xs.reversed().reversed()"
kestrel search "chain rule"            # words from a name, a file or a description
```

```text
CommutativeRing.distributeLeft  (std.algebra)
    (a b c : Self) : a * (b + c) = a * b + a * c
```

A letter used twice stands for one term. A name that some file declares means that
declaration. Theorems that say exactly the pattern come first, then those that say it with
its sides swapped, then those where it is a part. `--json` prints every answer with its
file and line. The command reads statements and checks no proof.

## Checked files

`kestrel check`, `run`, `test` and `build` remember a file whose proofs all
checked. The next command that imports it skips those proofs while the file, its
imports and the compiler stay the same. The file you name on the command line is
always proved again, and so is every file under `kestrel check --trusted`.
The compiler takes the theorems of `std` as checked, because its own tests prove
them.

## Kernel scope

The proof kernel reads `Nat`, `Int`, `Bool`, enums, functions, immutable classes, tuples
of up to eight parts, `Set[U]` and type variables.
It unfolds pure functions whose calls to themselves come to an end: each call
passes a piece of a value, or makes a number smaller. `decreases` names that
number when the compiler does not find it, and a theorem above the function can show that
it gets smaller. Members of `Set[U]` are
proof objects with `∈`, `⊆`, `∪`, `∩` and `ᶜ`; the runtime hash set's
`contains` is a separate computation. Proofs do not read tensors, or the `Complex` of
`std.complex`, which computes with `double`.

`double` rounds, so it has no laws and proofs do not compute with it. The exact
real numbers are `Real` in `std.real`. Programs cannot run a `Real`.

A trait can state laws: a `theorem` without a proof, which each class with the
trait proves. `Laws in traits` in SYNTAX.md has the rules. `Group` and `Ring` in
`std.algebra` list operations only, so the laws of `Z/2Z` are separate theorems
there.

## Proposition parameters and opaque theories

A theorem parameter of type `Prop` is an opaque proposition. The connectives
work on it like on any other proposition, so the propositional-logic worlds are
statements over parameters:

```kestrel
theorem identity(P : Prop) : P -> P by {
    intro h
    exact h
}

theorem contrapositive(P : Prop, Q : Prop) : (P -> Q) -> (not Q -> not P) by {
    intro h
    intro hn
    intro hp
    have hq := h(hp)
    exact hn(hq)
}
```

`exact P` is refused: a proposition parameter is not a proof of itself. A
theorem that quantifies over a proposition can be cited at another one, as in
`exact identity(Q, h)`; `apply identity` also works when the goal is an
implication with the same shape. The instantiation may be a compound
proposition, so `apply identity` proves `(A and B) -> (A and B)` and an opaque
predicate can take one:

```kestrel
opaque function says(a : Int, p : Prop) : Prop
axiom truth(a : Int, p : Prop) : says(a, p) -> p

theorem both(a : Int, A : Prop, B : Prop) : says(a, A and B) -> (A and B) by {
    intro h
    apply truth(a)
    exact h
}
```

A theorem may quantify over propositions directly: `forall P : Prop, P -> P`
is proved with `intro P` and applies at any proposition.

An `opaque` declaration names a symbol the kernel never unfolds. When its result
type may have no values, as in `opaque function pick[T]() : T`, the declaration
assumes there is one: it warns, and `--trusted` lists the theorems that use it.
It takes no `requires`. Its type is checked, it may return `Prop`, and `axiom`
statements give its laws:

```kestrel
opaque type Point
opaque function between(a : Point, b : Point, c : Point) : Prop

axiom betwSym(a : Point, b : Point, c : Point) : between(a, b, c) -> between(c, b, a)

theorem reverse(a : Point, b : Point, c : Point) : between(a, b, c) -> between(c, b, a) by {
    intro h
    apply betwSym
    exact h
}
```

`opaque function` may take type parameters and `Set` arguments, so a theory can
state `line(A, B) : Set[Point]` and membership axioms. `opaque` declarations
have no run-time representation: a call inside an ordinary function reports
`E_OPAQUE_BODY`. Axioms are admitted, so a theorem that relies on one is
reported as admitted and cannot satisfy a function's `requires`.

Other files may import a declaration marked `public`, as in
`public opaque function between(...) : Prop`, together with its public axioms.
Two files that each declare an opaque `f` have two functions, and an axiom about
one says nothing about the other.

## Functions as proof values

A theorem may take a function as a parameter or quantify over one. A function
parameter is applied directly, and a lambda may stand where a function is
expected:

```kestrel
theorem pointwise() : forall f : Nat -> Nat, forall n : Nat, f(n) = f(n) by {
    intro f
    intro n
    rfl
}

opaque function isMax(f : (Int, Int) -> Int) : Prop
function max2(a : Int, b : Int) : Int = if a < b { b } else { a }

axiom maxIsMax() : isMax((a : Int, b : Int) => max2(a, b))

theorem squareIsMax() : isMax((a : Int, b : Int) => max2(a, b)) by {
    apply maxIsMax
}
```

Application is ordinary term syntax: `f(n)`, `f(n, m)`, and `f(n)(m)` for a
curried type. `rfl` beta-reduces `((x : Nat) => x + 1)(n)` to `n + 1`. Function
types ignore parameter names, so `(x : Nat) -> Nat` and `(Nat) -> Nat` are the
same type. `ext n` proves `f = g` from `f(n) = g(n)`. A function parameter has
no run-time representation, so it exists only in proofs.

A sequence is a function from `Nat`, which is enough for limits:

```kestrel
opaque type Real
opaque function converges(f : Nat -> Real, L : Real) : Prop
opaque function limit(f : Nat -> Real) : Real
axiom limitSpec(f : Nat -> Real) : converges(f, limit(f))

theorem limitConverges(f : Nat -> Real) : converges(f, limit(f)) by {
    apply limitSpec
}
```
