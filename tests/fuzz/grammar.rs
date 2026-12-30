//! The parser differential of R-007, `fuzz::grammar`: the grammar's tree in the summary's shape, sources both parsers
//! accept or refuse alike, the inputs an open question excuses, and planted disagreements the comparison must find.

use frontend::diagnostic::FileId;
use frontend::syntax::parse;
use fuzz::grammar::{Agreement, GrammarTree, parse_compare, tree_sitter_parse, trees_compare};

/// `body` as a function's, below a scope line.
fn body_source(body: &str) -> String {
    format!("scope main;\nconst f := fn() {{\n{body}\n}};\n")
}

fn agreement(body: &str) -> Agreement {
    parse_compare(body_source(body).as_bytes()).unwrap_or_else(|problem| panic!("{body:?}: {problem}"))
}

const ACCEPTED: &[&str] = &[
    // The padding of a name, R-122.
    r"let size\   _x := position\ _x + a\  1\ _b;",
    r"let point := Point.{ x\  _1 = size.x\ _1 };",
    r"for\ _each(all\   _of);",
    r"retry { go(); } un\  til done;",
    r"let make := fn(na\ me: u32, $Ki\ nd: type) -> u32 { return na\ me; };",
    "retry 3 = let v := x;",
    "with 3 = let v := x and y { go(); }",
    "f a 3 = let v := x;",
    "if a + -> _ 1.5+;",
    "if a + -> b 1.5 { go(); }",
    "if a |> < b 3;",
    r#"while w + + _ x!f"s";"#,
    "while w + + _ x!;",
    "while w + + _ 3 + 4 {}",
    "if b w +!.1 else c;",
    "if b w +!. x else c;",
    "f a b!.c;",
    "f a b!.c {}",
    "f a b!.c d {}",
    "for a b!.{ c = 1 } {}",
    "f x! t y! u;",
    "with x =.. {}",
    "with x.y =.. { go(); }",
    "with x =..;",
    "f in..;",
    "if let v := x or.. {}",
    "x = bytes[from..];",
    "x = .{ ..3, ..count };",
    "switch p { case .{ x = 3, .. }: { }; }",
    "switch p { case .{ .., x = 3, }: { }; }",
    "if let .{ x = 3, .., } := p { }",
    "x = bytes[..to].count;",
    r#"x = f"{name(\"b\")}";"#,
    "x = T == fn(a: u32) -> u32;",
    "if T == (fn(a: u32) -> u32) { b(); }",
    "if a { b } c d = 1;",
    "const f := fn() -> struct { a: u32; } requires a > 0 { return x; };",
    "const f := fn() -> struct { a: u32; } requires a > 0 limit depth 3 { return x; };",
    "const f := fn() -> ?struct { a: u32; } requires a > 0 { return x; };",
    "const f := fn() -> union { a; b; } limit depth 3 { return x; };",
    "const f := fn() -> enum u8 { a; b; } requires a > 0 { return x; };",
    "const f := fn() -> distinct u8 requires a > 0 { return x; };",
    "const f := fn() -> distinct *struct { a: u32; } requires a > 0 { return x; };",
    "const f := fn() -> *mut struct { a: u32; } requires a > 0 { return x; };",
    "const f := fn() -> made: fn() -> struct { a: u32; } requires a > 0 { return x; };",
    "const f := fn() -> (struct { a: u32; } requires a > 0) requires b > 0 { return x; };",
    "const f := fn(a: struct { b: u32; } requires b > 0) -> u32 { return x; };",
    "const f: fn() -> struct { a: u32; } requires a > 0;",
    "const S := struct { a: struct { b: u32; } requires b > 0; } requires a.b > 1;",
    "const D := distinct u8 requires value > 0;",
    "pub const Count := pub distinct u32;",
    "pub const Sum := pub distinct(T: type) T;",
    "const f := fn(a: pub distinct u8) -> pub distinct u8 { return a; };",
    "open path with options { go(); }",
    "open f(x) with -y { go(); }",
    "switch with a { } { case _: {}; }",
    "if a { b(); } else with x { c(); }",
    "if a { b(); } with x { c(); }",
    "if a { with x { c(); } }",
    "let p := pair. 1.2;",
    "let p := pair.\n1;",
    "const g := fn(n: u32) -> ?fn(x: u32) -> u32 { return f; };",
    "const g := fn(n: u32) -> *fn(x: u32) requires n > 0 { return f; };",
    "const g := fn(n: u32) -> made: ?fn(x: u32) -> !fn() -> u8 limit depth 8 { return f; };",
    "if let -1 := v {}",
    "if a and let -1 := v and b {}",
    "while let -x := v or w {}",
    "switch v { case _ if let -1 := v and let 3 := w: {}; case -1: {}; }",
    "f a b;",
    "f a b {}",
    "f a b c;",
    "f a b 3;",
    "f a 3;",
    "f g -x {}",
    "f g if x {}",
    "f x limit iterations 3 {}",
    "assert -x;",
    "assert -x > 0;",
    "assert !x and y;",
    "f *x = 3;",
    "if a { b } else { c }",
    "if a { b } else if c { d } else { e }",
    "if a { b } c;",
    "if a { b } c d;",
    "if let .some(x) := y and x > 1 { z }",
    "while x > 0 limit iterations 8 { y; }",
    "while let .some(x) := f() limit none { y; }",
    "while:jobs let .some(x) := f() and x > 0 limit iterations 8 { continue jobs; }",
    "for x in 0..4 { y; }",
    "for:outer (a, b) in xs |> iter.enumerate() { y; }",
    "unroll for x in y { z; }",
    "with context.clock = &mut simulated { x; }",
    "with a = b { x; }",
    "return tail f(x);",
    "let x := if a { 1 } else { 2 };",
    "x!.bytes();",
    "x = y!.z;",
    "x = -1;",
    "let x := y!;",
    "defer x = 1;",
    "defer { x; }",
    "defer(.error) f();",
    "quote { x; };",
    "quote { x; }",
    "{ x; }",
    "[a, mut b] { x; }",
    r#"@trace("a") { x; }"#,
    "@align(8) let x := 1;",
    "#tag let x := 1;",
    "let x: *mut *T = &mut *y;",
    "f(&mut x, &mut *p);",
    "let x := (a, b);",
    "let x := (a,);",
    "let x := (a: u32, b: u32);",
    "let x := .{ a, b = c, .d = e };",
    "let x := T.{ a };",
    "let x := T.(a)!.b;",
    "const T.(_[_] = _) := f;",
    "const (if _ {_} else _) := f;",
    "const (for:_ _ in _ {_}) := f;",
    "const (_ ..) := f;",
    "sort(xs, (_ < _));",
    "let x: fn(*u8, u64) -> s64 = y;",
    "let x := fn(a) a.b;",
    "let x := fn(a) -> r: u32 requires r > 0 limit depth 3 { return a; };",
    "let x := fn(a: $T) requires T: Ordered and a > 0 { return a; };",
    // A membership test in the parentheses of a clause, R-084; with a `,` there, `name: T` is a tuple's element.
    "const f := fn(a: $T) requires (T: Numeric or T == b8) {};",
    "const f := fn(a: $T) requires (T == b8 or T: Numeric) and a > 0 {};",
    "const f := fn(a: $T) requires not (T: Ordered + Hashable) {};",
    "const f := fn(a: $T) requires not T: Numeric and not (not T: Plain and (a > 0 or T: types.Functor or a < b)) {};",
    "const f := fn(a: $T) requires (T: Numeric) {};",
    "const f := fn(a: $T) requires is_one(a, (T: Numeric or a is .some(_))) {};",
    "const f := fn(a: $T) requires T == (left: u32, right: *u8) {};",
    "const f := fn(a: $T) requires (a: u32 or b, c) == a {};",
    "const S := struct(T: type) { a: T; } requires (T: Numeric or T == char);",
    "let x := f() requires (x > 0 or x == y);",
    "let .some(x) := y else { return; };",
    "let x := f() requires x > 0;",
    "const S := struct(T: type) { a: T; @implicit b: T = 1; } requires a > 0;",
    "const E := enum open u8 { a = 1; b; };",
    "const U := union Tag { a; b: T; };",
    "const D := distinct(T: type) s64 requires value > 0;",
    "const D := distinct (a, b);",
    r#"let x := scope "a"(.{ b = 1 });"#,
    "const s := scope { const a := 1; };",
    "const g := fn($s: scope) {};",
    r#"let x := asm(.x86_64)[in rcx = counter, out low: u32 = eax, clobber rdx] { "rdpmc" };"#,
    "x[1..][0];",
    "f (3);",
    "x.1.2;",
    "switch if a { b } else { c } { case _: {}; }",
    "switch x { case a if b in c and let d := e: {}; }",
    "if a and let .some(b) := c and b > 2 and let d := b {} else {}",
    "while a and not b and let .some(c) := d limit iterations 3 {}",
    "switch x { case .a(b), 1..=3: {}; }",
    "switch x { case 0: 1; case 1: return; case 2: defer { b; }; case 3: x += 1; case _: if a { 1 } else { 2 }; }",
    "switch x { case a @ .b(c @ (1, d)), e @ 0 .. 3 if f: g(a); case h @LIMIT: {}; case i@(j, k): {}; }",
    "let a @ .{ b = c @ .d(e), .. } := f;",
    "let a@b := c;",
    "if let a @ .some(b) := c and let d @ (e, _) := f { }",
    "for a @ (b, c) in d { }",
    "for a @b in d { }",
    "switch x { case .a(b @C): {}; case (b @true, c): {}; case .{ d = b @C }: {}; }",
    "if let .a(b @C) := d { }",
    "let (a @B, c) := d;",
    "for (a @B, c) in d { }",
    "switch x { case 0 if switch k { case _: true; }: 1; case 1 if if a { b } else { c }: 2; }",
    "switch x { case 0 if loop { break; }: 1; case 1 if a and switch k { case _: true; } and b == c: 2; }",
    "switch x { case 0 if if a { b } else { c } and d: 1; case 1 if a and if b { c } and android: 2; }",
    "switch x { case 0 if if a { b } android { c } and d: 1; case 1 if if a { b }\n and d: 2; }",
    "switch x { case 0 if let .a(b) := c and switch b { case _: d; } and let e := f: 1; }",
    "if a: return;",
    "if a: return b; c;",
    "if a and b == c: f(d);",
    "if let .some(a) := b and c: return a;",
    "loop { if a: break; if b: continue; }",
    "loop:l { if a: break l b; if c: continue l; }",
    "switch x { case 0: if a: return; case _: { if b: return; }; }",
    "f a: return;",
    "defer if a: b();",
    "defer(.error) if a: b();",
    "switch x { case 0: defer if a: b(); }",
    "if a()!: return .b(1);",
    "if a?: return;",
    "if let .some(b) := a!: return b;",
    "if b and a!: return;",
    "switch x { case 0 if a()?: {}; case 1..: {}; case b!: {}; }",
    "f a; if b: return; g c; f a: return;",
    "if a:b; if (a):b();",
    "switch x { case with false: {}; case with .a(b): {}; case _: {}; }",
    "f a { b; } letter c { d; } with e { }",
    "f a { b; } c d: return;",
    "while a limit iterations 3: return;",
    "if let .some(a) := b and c <= d = e { }",
    "switch a in b { case _: {}; }",
    "loop:a limit iterations 3 and calls 4 { x; }",
    "loop limit iterations N * 2 { x; }",
    "block:a { break a 1; }",
    "break;",
    r#"let x := f"a {b} {{ {c}";"#,
    "fn() {};",
    "let x := a and not b or c is .some(_);",
    "x is .some(y);",
    "let x := a[..];",
    "let x := f(..);",
    "let x := retry 3 { y };",
    r#"let x := @trace("a") { 1 };"#,
    "if a {} else switch b { case _: {}; }",
    "if a {} else b;",
    "if switch a { case _: { b }; } { c }",
    "if a;",
    "f if a { b }",
    "x = if a { 1 } else { 2 };",
    "x = fn() {};",
    "unroll x in y { z; }",
    "x\n*y = 3;",
    "let x: T =1;",
    "x =1;",
    "x+=1;",
    "for x in (a in b) { c; }",
    "let x := (+);",
    "f a -b;",
    "f a s64.(3);",
    "f // x\n a;",
    "f + // x\n a;",
    r#"let x := "// a";"#,
    r#"let x := "a\\n// b" ;"#,
    r#"let x := f"// a {b // c} // d";"#,
    "f a b[3];",
    r#"let x := f"// a {b} d";"#,
    r#"let x := f"a {{b // c}} d {{{x}";"#,
    r#"let x := f"//{{ {b} // d";"#,
    "f a+ b;",
    "f x! times {}",
    r#"let y := (g f"{x}"+ count);"#,
    "f x! times -3;",
    "for x in 1.. { y; }",
    "f -x+ g;",
    "f let x := y {}",
    "f r v scope v d;",
    "f r v v b v scope v;",
    "v r v v bytes v scope v;",
    "f r s t scope v d;",
    "f r s t scope v d v e;",
    "f r s t u 3 d v e;",
    "f a b c d e f g h i 3 j k l;",
    "let x := distinct T.a;",
    "x!.b;",
    "let x := a + distinct *T;",
    "let x := distinct T!.a;",
    "let x: *distinct *T = 3;",
    "f - x;",
    "f a - x;",
    "f a -x;",
    "x in y;",
    "if a in b {}",
    "f a in b c {}",
    "f a {} b in c {}",
    "f a {} b else c;",
    "f a {} b else {}",
    "f in b;",
    "if a {} b in;",
    "a |.. b;",
    "f x! t -y! u;",
    "x! and y;",
    "if x! and y! or z {}",
    "assert B ==u32 = 2;",
    "if a |> < b { go(); }",
    "let x := a! in b;",
    "const 1.a := f;",
    "f x! g (3);",
    "f a b.c;",
    r#"f a b"x";"#,
    "const x := 3 + struct { a: u32; } requires a > 0;",
    "f a b(3);",
    "f its target(){}",
    "if count ==1 { a(); }",
    "for index ..count {}",
    "const S := struct(T: type) { a: T; } requires a > 0 limit depth 3;",
    "const S := struct(T: type) { a: T; } limit depth 3;",
    "const S := distinct(T: type) T limit depth 3;",
    "f ..=a in b;",
    "if x! and y {}",
    "f a -b c {}",
    "const (_ .+ _) := f;",
    "const (_ or not _) := f;",
    "const (retry _ {_}) := f;",
    "const (scaled _ by _) := f;",
    "const (_ by _) := f;",
    "const (~ _) := f;",
    "const (_?) := f;",
    "const (_ or _) := f;",
    "const (_[_] = _) := f;",
    "const (.{ _ }) := f;",
    "const (T[_]) := f;",
    "const (_ + ) := f;",
    r#"break a f"x";"#,
    "let x := (step >m = y);",
    "return left u32 = + right;",
    "xs.map(fn(p) if p < 100 { p } else { .none });",
    "let x := fn(v) switch v { case _: { 1 }; };",
    "let x := fn(a) retry 3 { a };",
    "if ready [total] { total; }",
    "for x in xs [total, mut y] { total; } else [] { y; }",
    "retry [a] { a; } c [b] { b; }",
    "f a b [c] { c; }",
    "f a b[c] { c; }",
    "let x: *mut T = &mut y;",
    "f ..b=a in c;",
    r#"let x := f"a {1 2}";"#,
    "let y := fn(v) v +1;",
    "f *x in y {}",
    "defer f *x = 0;",
    "defer(.error) f *x = 0;",
    "quote { f *x = y + 1 };",
    r#"let x := f"[{if a { \"b { \"c\" }]";"#,
    "f *x.y in z {}",
    "const T.(_.+ _) := f;",
    r#"asm(.x)[in a2 = base +1] { "a" }"#,
    "g(&mut *p);",
    "const g := fn(p: *mut *u8, q: *mut *mut u8) -> *mut *u8 {};",
    "const S := struct { p: *mut *u8; };",
    "const g := fn() limit depth 8 and calls 1 {};",
    "loop limit iterations 8 and depth 4 { break; }",
    "loop limit iterations N + 1 { break; }",
    "let y := not *p;",
    "let y := a and not -p;",
    "const g := fn() -> @must_use u8 { return 1; };",
    "let .{ width as w, height, inner = .{ depth as d, .. } } := size;",
    "const .{ println as say } := scope \"std/io\";",
    "switch shape { case .circle(.{ radius as r }): { r }; }",
    "for .{ key as k, value } in map { }",
    "x.as(y);",
    "quote { loop:$label limit $bound { while:$label a limit iterations $bound { b; } } };",
    "const (let _ := _ else {_}) := f;",
    "const (if _: _) := f;",
    "const (if let _ := _ and _: _) := f;",
    "const (unless _ or _: _) := f;",
    "const (guard _ {_} otherwise _: _) := f;",
    "const (guard {_} otherwise _: _) := f;",
    "const (every _ limit _: _) := f;",
    "const (retry _ limit _ otherwise _) := f;",
    "const (retry _ limit _ otherwise _ {_}) := f;",
    "const (retry _ limit _ otherwise _: _) := f;",
    "const a := core.(retry _ limit _ otherwise _);",
    "let x := retry a limit iterations 3 otherwise b;",
    "const (while:_ _: _) := f;",
    "const a := core.(guard _ {_} otherwise _: _);",
    "const (if _ {_} else _: _) := f;",
    "const (if else _: _) := f;",
    "const (unroll _: _) := f;",
    "if a { b(); } else c: return;",
    "if else a: return;",
    "unroll a: return;",
    "const a := core.(if _: _);",
    "const (while let _ := _ and _ limit _ {_}) := f;",
    "const (for:_ _ in _ {_}) := f;",
    "const (while:_ _ limit _ {_}) := f;",
    "const (while:_ let _ := _ and _ limit _ {_}) := f;",
    "const (clamp _ to _) := f;",
];

const REFUSED: &[&str] = &[
    "const f := fn() -> distinct fn() -> u32 { return x; };",
    "const f := fn() -> distinct *fn() -> u32 { return x; };",
    "with x = 1 { b } y = 2;",
    "let x := if a { 1 } else { 2 } c = 3;",
    "const D := pub struct { a: u32; };",
    "const D := distinct pub u8;",
    "const pub distinct u8 := a;",
    "if let pub distinct u8 := a { b }",
    "@m pub distinct u8;",
    "if a { b } c = 1;",
    "if a { b } c += 1;",
    "if a { b } c.d = 1;",
    "const f := fn() -> (struct { a: u32; } limit depth 3) requires a requires b { return x; };",
    "f with a {}",
    "if a with limit depth 3 {}",
    "switch fn(x: u32) { case _: {}; }",
    "switch x { case 1 { } }",
    "switch x { case 1: { } }",
    "switch x { case 1: a; b; }",
    "switch x { case 1: }",
    "switch x { case 1:; }",
    "switch x { case 0: return;; }",
    "switch x { case 0: break;; }",
    "switch x { case 0: a = 1;; }",
    "switch x { case 0: const a := 1;; }",
    "switch x { case 0: defer a();; }",
    "switch x { case 0: a();; }",
    "switch x { case 0: { };; }",
    "switch x { case 0: 1, case _: 2, }",
    "switch x { case .some (x): x; }",
    "switch x { case .some(x) x > 1: x; }",
    "switch x { case .none .some(_): 1; }",
    "switch x { case 0 1 2: 1; }",
    "switch x { case 0 if a or switch k { case _: true; }: 1; }",
    "switch x { case @inline: {}; }",
    "switch x { case a @: {}; }",
    "let x := a @ .b;",
    "if a: b = 1;",
    "if a: { return; }",
    "if a: b + 1;",
    "if a: return; else { b; }",
    "if a { b; } else if c: return;",
    "let x := if a: return;",
    "if a:",
    "if: return;",
    "f(g @trace(\"a\") { x; });",
    "if let a := b = c { }",
    "switch g == fn() { case _: {}; }",
    "if fn() x { }",
    "if a { b(); }; go();",
    "f *x += 3;",
    "if a { b } c(d);",
    "let x := if a { 1 } else { 2 } + 3;",
    "let x := switch a { case _: { 1 }; } + 3;",
    "defer let x := 1;",
    r#"@trace("a") x;"#,
    "#tag { x; }",
    "let x := mut y;",
    "let x := ();",
    "let x := (a: u32);",
    "let x := .{ a + b = c };",
    "let x := (a = b);",
    "let limit := 1;",
    "let as := 1;",
    "let x := width as w;",
    "let (width as w, height) := size;",
    "let .{ width as mut w } := size;",
    "let .{ inner as .{ depth } } := size;",
    "let .{ inner as i = .{ depth } } := size;",
    "let .{ inner.depth as d } := size;",
    "let .{ .width as w } := size;",
    "f a as b { }",
    "limit = 1;",
    "let x := fn(a) limit depth 3 requires r > 0 { return a; };",
    "x[1, 2];",
    "x [1];",
    "let x := 1; ;",
    "{ x; };",
    "let x := 1 + retry 3 { y };",
    "if a\n{ b }\nelse { c }",
    "const @x;",
    "f a() b(3);",
    "if a {b} f(x);",
    r#"let x := f"a" // c"#,
    "f x! times + 3;",
    "let x: *mut&mut y;",
    "switch if(1 & 2) ^ 3 { case _: {}; }",
    "x = bytes[from ..];",
    "x = .{ a = 1, ..base };",
    "x = T.{ ..base, a = 1 };",
    "x = bytes[.. to];",
    r#"x = f"{name("b")}";"#,
    "if T == fn(a: u32) -> u32 { b(); }",
    "let x := distinct T + 3;",
    "f a b + 3 {};",
    "f a + b! t -c {};",
    "f x tot:al;",
    "let x := a |mut >;",
    "moved = mut b;",
    "f rows ==fn() {};",
    "f its(3){};",
    "const x := 3 limit depth 3;",
    "a *u32 = sized -1;",
    r#"asm(.x)[low: u32 = eax] { "a" };"#,
    r#"asm(.x)[in low: u32 = eax, rcx, clobber rdx] { "a" };"#,
    "while limit none {}",
    "f x! 3;",
    "f x! g(3);",
    "f x! g 3 {};",
    "const (_ + -> _) := f;",
    "const (_ += _) := f;",
    "const (step -_ step) := f;",
    "const (retry{_}) := f;",
    "let x := distinct *T + 3;",
    "let x := distinct !T + 3;",
    "const (when _ {_} otherwise ! _) := f;",
    "const E := enum() u8 { a; };",
    "return middle(count)! mut + 1;",
    "let f: fn(a: *u8)=- -> u64;",
    "let f := fn(a: u64) requires a > mut b: c { return a; };",
    // An `or` of a clause stands in parentheses, R-240, and a membership test in a clause, R-084.
    "const f := fn(a: u32) requires a > 0 or a == b {};",
    "const f := fn(a: $T) requires T: Numeric or T == b8 {};",
    "const f := fn(a: $T) requires T: Numeric and T == b8 or T == u8 {};",
    "const D := distinct u8 requires value == 0 or value > 9;",
    "let x := f() requires x > 0 or x == y;",
    "let x := (T: Numeric);",
    "let x := (T: Numeric or T == b8);",
    "if (T == b8 or T: Numeric) {}",
    "const f := fn(a: $T) requires (a or T: Numeric, b) == a {};",
    "const f := fn(a: $T) requires is_one(T: Numeric) {};",
    "if let scope.some(entry) := x {}",
    "for:ou(a, b) in xs { y; }",
    "for:ou[a] { y; }",
    "xs.map(fn(p) p + if a { b });",
    "loop:$label { a; }",
    "block:$label { a; }",
    "while:$label a { b; }",
    "loop limit $bound { a; }",
    "loop limit iterations $bound { a; }",
    "quote { loop limit $bound and calls 3 { a; } };",
    "quote { loop limit calls 3 and $bound { a; } };",
    "let .some(mut a) := b else { return; };",
    "const (_ := _) := f;",
    "const (let _ := _) := f;",
    "const (if a: _) := f;",
    "if a>= b: break;",
    "if a: b 1.2c;",
    "if a: 12kmc;",
    "let x := (if a: b);",
    "let x := (u32.(u@lang8.(0x0)) % 1);",
    "const (let _ := found else {_}) := f;",
    // Marks stand before a declaration, a field, a parameter, a result type and a block alone, R-073.
    "@trace f();",
    "@trace return;",
    "@trace x = 1;",
    "#T.{} f();",
    "return @a 0;",
    "let x := @a 1;",
    "f(@a x);",
    "let x := #A.{} { 1 };",
    "let g := fn() -> u8 { @a 0 };",
    "@ inline const g := fn() {};",
    "@std .inline const g := fn() {};",
    // A mark is no pattern for the whole, R-212.
    "switch x { case .a(w @not): w; case _: 2; }",
    // Padding needs spaces and the rest of the name behind it, and stands in names alone, R-122.
    r"let size\_x := 1;",
    r"let size\_x\_y := 1;",
    r"let size\   := 1;",
    "let size\\\t_x := 1;",
    "let size\\\n_x := 1;",
    "loo\\ p limit iterations 5 {}",
    "if a {} els\\ e {}",
    r"let \  size := 1;",
    r"re\ turn;",
    r"let i\ f := 1;",
    r#"let text := f\ m"x";"#,
    // A reserved word names nothing, R-122.
    "let if := 3;",
    "let (if, b) := t;",
    "let .some(while) := t else { return; };",
    "let mut for: u32 = 1;",
    "const while := fn() {};",
    "const g := fn() -> if {};",
    "const g := fn(x: if) {};",
    "const g := fn(switch: u8) {};",
    "const x: while = 1;",
    "let S := struct { in: u8; };",
    // `mut` follows a `&` or a `*`, once, or a `let`, R-047, R-210.
    "mut a = 3;",
    "let y := &mut mut a;",
    "const g := fn(x: mut u8) {};",
    "const g := fn(x: *mut mut u8) {};",
    "const g := fn(mut a: u8) {};",
    "const mut a := 1;",
    // A struct holds fields alone, and a scope `const` declarations alone, R-210.
    "const S := struct { let a := 1; };",
    "const S := struct { a: u8; let b := 2; };",
    "const S := struct { const a := 1; };",
    "const s := scope { let a := 1; };",
    "const s := scope { main(); };",
    // A value follows `:=` without a type and `=` after one, R-210.
    "let x: u8 := 3;",
    "let x = 3;",
    "let _ = 2;",
    "const g = 1;",
    "const g: u8 := 1;",
    // An assignment is no value, R-269, and a statement that ends in a block takes no `;`, R-027.
    "{ a = b }",
    "let x := { a = 2 };",
    "a = b = c;",
    "a += b = c;",
    "return a = b;",
    "let x := a = b;",
    "let x := .{ y = a = b };",
    "loop {};",
    "block:a {};",
    "switch true { case true: {}; case false: {}; };",
];

/// Sources of a file's scope, which holds `const` declarations alone, R-210.
const SCOPE_REFUSED: &[&str] = &[
    "main();",
    "let a := 1;",
    "let mut a: u8 = 1;",
    "@align(8) let a := 1;",
    "a = 1;",
    "return;",
    "{ }",
    "if a { b }",
    "@ c_import(.{ library = \"c\" }) const w: fn(x: s32) -> s32;",
];

#[test]
fn both_parsers_accept_the_core_forms_with_equal_outlines() {
    for body in ACCEPTED {
        assert_eq!(agreement(body), Agreement::Accepted, "{body:?}");
    }
}

#[test]
fn both_parsers_refuse_what_the_spec_refuses() {
    for body in REFUSED {
        assert_eq!(agreement(body), Agreement::Refused, "{body:?}");
    }
    for text in SCOPE_REFUSED {
        let source = format!("scope main;\nconst main := fn() {{}};\n{text}\n");
        assert_eq!(parse_compare(source.as_bytes()), Ok(Agreement::Refused), "{text:?}");
    }
    // The language's whitespace is a space, a tab and the line breaks, and a file opens with its scope line, R-238.
    let stray: &[&[u8]] = &[
        b"scope main;\nconst x := 1;\x0c\n",
        b"scope main;\nconst x := 1;\n\x0c",
        b"scope main;\x0b\nconst x := 1;\n",
        b"\xef\xbb\xbfscope main;\nconst x := 1;\n",
    ];
    for source in stray {
        assert_eq!(parse_compare(source), Ok(Agreement::Refused), "{:?}", String::from_utf8_lossy(source));
    }
    let no_scope_line: &[&[u8]] = &[b"", b"const x := 1;\n", b"/// doc\nscope main;\n", b"scope main;\n// \xff\n"];
    for source in no_scope_line {
        assert_eq!(parse_compare(source), Ok(Agreement::Refused), "{:?}", String::from_utf8_lossy(source));
    }
}

#[test]
fn only_the_open_questions_inputs_are_skipped() {
    assert_eq!(agreement("x +/ y;"), Agreement::SkippedSlashRun);
    assert_eq!(agreement("if a { b(); } return 1;"), Agreement::SkippedReservedAfterBlock);
    let deep = format!("x = {}1{};", "(".repeat(300), ")".repeat(300));
    assert_eq!(agreement(&deep), Agreement::SkippedNesting);
    let deep_beside_number = format!("let y := 0755;\n{deep}");
    assert_eq!(agreement(&deep_beside_number), Agreement::SkippedNesting);
    // An excused input beside another disagreement excuses nothing.
    for excused in ["x +/ y;", "if a { b } return 1;"] {
        let body = format!("f *a in in;\n{excused}");
        assert!(parse_compare(body_source(&body).as_bytes()).is_err(), "{body:?}");
    }
    assert_eq!(agreement("x +// a comment\ny;"), Agreement::Accepted, "a run ends before a comment");
    assert_eq!(agreement("if a { b(); }\nreturn 1;"), Agreement::Accepted, "the next line is another statement");
    assert_eq!(agreement("if a { b }\nc = 1;"), Agreement::Accepted, "the next line is another statement");
}

/// The hand parser alone judges a number, R-262: the trees around a malformed one are compared, and a `.` that misses
/// its digit is refused.
#[test]
fn a_malformed_number_is_compared_and_a_bare_dot_refused() {
    for number in ["0755", "12km", "0x1.8", "0b12", "1__0"] {
        assert_eq!(agreement(&format!("let x := {number};")), Agreement::Accepted, "{number}");
    }
    for dot in ["let x := 5. y;", "let x := 5.\ny();", "5. a = 4;", "f(5. (a) + b);", "5. 1;", "5.// c\ny();"] {
        assert_eq!(agreement(dot), Agreement::Refused, "{dot}");
    }
    assert!(parse_compare(b"scope main;\nlet x := 0755;\n").is_ok_and(|agreement| agreement == Agreement::Refused));
    // Another error beside the number refuses the source.
    assert_eq!(agreement("let x := 0755 );"), Agreement::Refused);
}

#[test]
fn a_reserved_value_names_no_parameter_or_binding() {
    for source in [
        "const f := fn(true) { };",
        "const f := fn(scope) { };",
        "const f := fn(a: u8, @noalias false: b8) { };",
        "let true: b8 = x;",
        "let mut true := x;",
        "const f := fn() { let mut // c\n true := g(); };",
        "const f := fn(// c\n true) { };",
        "const f := fn() { let // c\n true: b8 = x; };",
    ] {
        assert_eq!(agreement(source), Agreement::Refused, "{source}");
    }
    for source in [
        "const f := fn(a: b8 = true) { };",
        "let true := f() else { return; };",
        "const f := fn() { let true // c\n := g() else { return; }; };",
    ] {
        assert_eq!(agreement(source), Agreement::Accepted, "{source}");
    }
}

#[test]
fn summary_starts_words_and_marks_at_their_first_letter() {
    let source = "scope main;\n@gpu.layout(.a)\nconst f := fn() { if a { b } else { c } };\n";
    let summary = tree_sitter_parse(source.as_bytes()).expect("the grammar parses");
    assert_eq!(summary.error, None);
    let texts: Vec<&str> = (0..summary.kinds.len())
        .map(|index| &source[summary.starts[index] as usize..summary.ends[index] as usize])
        .collect();
    assert!(texts.contains(&"gpu") && texts.contains(&"layout") && texts.contains(&"else"), "{texts:?}");
    assert!(texts.iter().all(|text| !text.starts_with(' ')), "no node starts at a blank: {texts:?}");
    assert_eq!(summary.depths.first(), Some(&0));
    let broken = tree_sitter_parse(b"scope main;\nconst := 1;\n").expect("the grammar parses");
    assert!(broken.error.is_some(), "an error node is kept");
}

/// Each change to one side's tree is a disagreement the comparison names, so agreement is no accident of it.
#[test]
fn a_planted_disagreement_is_found() {
    let source = body_source("let total := a + b * c;\nif total > 3 { print(total); } else { stop(); }");
    let tree = parse(source.as_bytes(), FileId(0), "main");
    let grammar = tree_sitter_parse(source.as_bytes()).expect("the grammar parses");
    let compare = |grammar: &GrammarTree| trees_compare(grammar, &tree, source.as_bytes());
    assert_eq!(compare(&grammar), Ok(Agreement::Accepted));

    let mut refused = grammar.clone();
    refused.error = Some(0..1);
    assert!(compare(&refused).is_err_and(|problem| problem.contains("the hand parser accepts it")));

    let kind_of = |text: &str| {
        let at = source.find(text).expect("the text stands in the source") as u32;
        (0..grammar.kinds.len()).rfind(|&index| grammar.starts[index] == at).expect("a node starts there")
    };
    // Every node stands where it did, and the spacing makes an infix and a prefix `-` a postfix and an infix one,
    // R-257.
    let spaced = body_source("let total := a -  -b;");
    let respaced = spaced.replace("a -  -b", "a_- _-b");
    let spaced_tree = parse(spaced.as_bytes(), FileId(0), "main");
    let spaced_grammar = tree_sitter_parse(spaced.as_bytes()).expect("the grammar parses");
    assert_eq!(trees_compare(&spaced_grammar, &spaced_tree, spaced.as_bytes()), Ok(Agreement::Accepted));
    let problem = trees_compare(&spaced_grammar, &spaced_tree, respaced.as_bytes());
    let problem = problem.expect_err("the fixities differ");
    assert!(problem.contains("InfixOperator") && problem.contains("PostfixOperator"), "{problem}");
    let mut mutable = grammar.clone();
    mutable.mutables.push(0);
    assert!(compare(&mutable).is_err_and(|problem| problem.contains("`mut`")));
    for (what, index) in [("a name", kind_of("total")), ("an operator", kind_of("* c")), ("a word", kind_of("else"))] {
        let mut moved = grammar.clone();
        moved.ends[index] += 1;
        assert!(compare(&moved).is_err(), "{what} one byte longer");
        let mut dropped = grammar.clone();
        dropped.kinds.remove(index);
        dropped.depths.remove(index);
        dropped.starts.remove(index);
        dropped.ends.remove(index);
        assert!(compare(&dropped).is_err(), "{what} missing");
    }

    let other = body_source("let total := a + b * ;\nif total > 3 { print(total); } else { stop(); }");
    let reported = parse(other.as_bytes(), FileId(0), "main");
    let problem = trees_compare(&grammar, &reported, source.as_bytes());
    assert!(problem.is_err_and(|problem| problem.contains("the grammar accepts it")));
}
