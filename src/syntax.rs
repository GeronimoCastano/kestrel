use crate::source::{SourceFile, Span};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxKind {
    File,
    Project,
    Import,
    ImportNames,
    Package,
    Dependency,
    Function,
    /// `opaque function ...` or `opaque type ...`: a proof-only declaration
    /// with no body and no run-time representation.
    Opaque,
    /// The base type and the relation of a `quotient`, inside its class node.
    Quotient,
    Constructor,
    /// Marker on the synthesized constructor of a class header.
    PrimaryConstructor,
    Class,
    Trait,
    Enum,
    Variant,
    Alias,
    OperatorDeclaration,
    Const,
    Attribute,
    /// The contiguous `///` block that touches a declaration; its children are `DocLine`s.
    Doc,
    /// One line of a documentation block, without the `///` marker.
    DocLine,
    Modifier,
    /// The `boundary` line that starts a file allowed to write C: `import c`,
    /// `import trusted` and `unsafe`. Only that file may bind C.
    Boundary,
    /// `handle Name : double`: an opaque type that only a boundary file makes.
    Handle,
    Has,
    TypeParameters,
    TypeParameter,
    Bound,
    ParameterList,
    Parameter,
    ReturnType,
    Effects,
    Requires,
    Ensures,
    Decreases,
    /// `invariant <expression>` in a class body.
    Invariant,
    TypeName,
    TypeApplication,
    OptionalType,
    LiteralType,
    IndexedType,
    TupleType,
    ShapeType,
    FunctionType,
    UnionType,
    BorrowType,
    MutableType,
    DynType,
    AssociatedType,
    AssociatedTypeDeclaration,
    Name,
    Literal,
    Hole,
    Group,
    Tuple,
    List,
    /// `..xs` in a list literal: every item of the Iterable `xs`, in order. The child is the
    /// Iterable.
    Spread,
    /// `if c { item }` in a list literal, with no final else. Children are the condition, the
    /// item, and an optional `ListIf` or `ListIfLet` for the next `else if`.
    ListIf,
    /// `if let p := e { item }` in a list literal, with no final else. Children are the pattern,
    /// the scrutinee, the item, and an optional `ListIf` or `ListIfLet` for the next `else if`.
    ListIfLet,
    Comprehension,
    /// `{x : U | P}`: the set of values of `U` that satisfy `P`.
    SetBuilder,
    /// `choose x : T, P(x)`: some value with the property.
    Choose,
    /// `{a, b}`, `{a}` or the empty set `∅`.
    SetLiteral,
    /// A later `for p in xs if g` clause of a comprehension, nested inside the earlier ones.
    ComprehensionFor,
    /// The type an `extend` block adds a function to, kept as the first child of that function.
    ExtendTarget,
    Call,
    Argument,
    NamedArgument,
    ArrowArgument,
    BracketApplication,
    /// `a[i]` on an Array (Q53).
    Index,
    Slice,
    /// `a..b`, a half-open Int range. A missing bound is a Hole, which the checker refuses.
    Range,
    /// `a..=b`, a closed Int range. It includes b even when b is the largest Int.
    RangeInclusive,
    Member,
    OptionalMember,
    Record,
    RecordField,
    Unary,
    Binary,
    Pipe,
    Propagate,
    Coalesce,
    Try,
    Catch,
    Finally,
    Lambda,
    LambdaParameters,
    Block,
    If,
    /// `when target.<fact> ...`: a branch chosen from facts about the build host.
    When,
    Match,
    MatchArm,
    Guard,
    Binding,
    /// `final this.radius : double := radius` inside a constructor.
    FieldDeclaration,
    Assignment,
    For,
    ForBinding,
    While,
    /// The condition of a `while let`, which leaves its loop from inside.
    Always,
    Return,
    Break,
    Continue,
    Using,
    Unsafe,
    Scope,
    Spawn,
    Async,
    Await,
    Cancel,
    TaskReady,
    Otherwise,
    PatternName,
    PatternWildcard,
    PatternLiteral,
    PatternConstructor,
    /// One named payload of a case pattern: `height = h`.
    NamedPattern,
    PatternTuple,
    PatternList,
    PatternRest,
    /// `p | q` as a whole match arm pattern; the children are the alternatives.
    PatternAlt,
    /// `a..b`, a half-open integer range.
    PatternRange,
    /// `a..=b`, a closed integer range.
    PatternRangeInclusive,
    FormatString,
    FormatText,
    Interpolation,
    FormatSpec,
    /// The `=` of `{x=}`: the value's debug form, when no format spec follows.
    FormatDebug,
    Theorem,
    /// An unnamed theorem that is checked but cannot be cited.
    Example,
    /// A named statement accepted without a proof.
    Axiom,
    Proposition,
    /// `forall (n : Nat), P` or `forall n : Nat, P` in a statement.
    Forall,
    /// `exists (n : Nat), P` or `exists n : Nat, P` in a statement.
    Exists,
    /// The proof that a block's condition holds, bound by `if h : cond` or `while h : cond`.
    /// Its child is the condition. The parser makes it, and a program cannot write it (Q115).
    ProofWitness,
    /// The braces after a theorem header; its child is the proof block.
    Proof,
    /// `induction n { Zero => p, Succ(k) ih => q }` inside a proof.
    Induction,
    /// `simp` or `simp [rule, ...]` inside a proof.
    Simp,
    /// Optional trusted arithmetic solver inside a proof (Q72).
    Smt,
    /// `arith`, `algebra` or `auto` inside a proof, with the facts to use.
    Automation,
    /// The set in `forall x ∈ S, P`, in place of a type.
    Membership,
    /// The `by { ... }` block of a theorem, whose child is a TacticScript.
    TacticProof,
    /// A newline-separated sequence of tactics.
    TacticScript,
    /// One tactic invocation; its first child is the keyword.
    Tactic,
    /// The facts that `rw [h] at k` changes.
    TacticPlace,
    /// A `{ ... }` block of tactics, used by repeat, try and proof branches.
    TacticBlock,
    /// One `pattern => { ... }` branch of a tactic-level cases or induction.
    TacticBranch,
    Operator,
    /// The synthetic literal `1` inside a desugared `++`/`--` statement.
    One,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub kind: SyntaxKind,
    pub span: Span,
    pub children: Vec<Node>,
}

impl Node {
    /// Whether a list literal holds a spread or a conditional item, so its item count is not
    /// the length of the list it builds.
    pub fn list_has_forms(&self) -> bool {
        self.children.iter().any(|child| {
            matches!(
                child.kind,
                SyntaxKind::Spread | SyntaxKind::ListIf | SyntaxKind::ListIfLet
            )
        })
    }

    /// An `if let` without an `else`: a match whose last arm the parser added.
    pub fn is_open_if_let(&self) -> bool {
        self.kind == SyntaxKind::Match
            && self
                .children
                .last()
                .is_some_and(|arm| arm.kind == SyntaxKind::MatchArm && arm.span.range().is_empty())
    }

    pub fn new(kind: SyntaxKind, span: Span, children: Vec<Node>) -> Self {
        Self {
            kind,
            span,
            children,
        }
    }

    pub fn leaf(kind: SyntaxKind, span: Span) -> Self {
        Self::new(kind, span, vec![])
    }

    pub fn child(&self, kind: SyntaxKind) -> Option<&Node> {
        self.children.iter().find(|child| child.kind == kind)
    }

    /// The function or type that an `opaque` declaration declares.
    pub(crate) fn opaque_declaration(&self) -> Option<&Node> {
        (self.kind == SyntaxKind::Opaque)
            .then(|| self.children.last())
            .flatten()
    }

    /// Before optional chaining, ?. was two tokens: postfix propagation
    /// followed by member access. The checker keeps that meaning for Error unions.
    pub(crate) fn propagated_member(&self, source: &SourceFile) -> Self {
        let receiver = &self.children[0];
        let end = source.text[receiver.span.end..self.children[1].span.start]
            .find('?')
            .map_or(receiver.span.end, |offset| receiver.span.end + offset + 1);
        let propagation = Self::new(
            SyntaxKind::Propagate,
            Span::new(receiver.span.start, end),
            vec![receiver.clone()],
        );
        Self::new(
            SyntaxKind::Member,
            self.span,
            vec![propagation, self.children[1].clone()],
        )
    }

    /// The places that an assignment changes: `a` and `b.c` in `(a, b.c) = (1, 2)`.
    pub(crate) fn assigned_places(&self) -> &[Node] {
        match self.children.first() {
            Some(target) if target.kind == SyntaxKind::Tuple => &target.children,
            _ => &self.children[..self.children.len().min(1)],
        }
    }

    pub fn descendants(&self) -> impl Iterator<Item = &Node> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            let node = pending.pop()?;
            pending.extend(node.children.iter().rev());
            Some(node)
        })
    }

    pub fn dump(&self, source: &SourceFile) -> String {
        let mut output = String::new();
        let mut pending = vec![(self, 0)];
        while let Some((node, depth)) = pending.pop() {
            let text = if node.children.is_empty() {
                format!(" {:?}", source.slice(node.span))
            } else {
                String::new()
            };
            writeln!(
                output,
                "{}{:?}@{}..{}{}",
                "  ".repeat(depth),
                node.kind,
                node.span.start,
                node.span.end,
                text
            )
            .unwrap();
            pending.extend(node.children.iter().rev().map(|child| (child, depth + 1)));
        }
        output
    }
}
