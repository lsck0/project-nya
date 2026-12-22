//! Properties over seeded inputs: the lexer is lossless.

use frontend::syntax::{TokenKind, lex};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

const INPUT_LENGTH_MAX: u64 = 256;
const PIECE_COUNT_MAX: u64 = 48;
/// Fragments of every token shape and of their edges, joined at random into token-shaped input.
const PIECES: &[&[u8]] = &[
    b"scope",
    b"main",
    b";",
    b" ",
    b"\n",
    b"\t",
    b"\r\n",
    b"//! file",
    b"/// doc",
    b"// note",
    b"//",
    b"/",
    b"0x1.8p3",
    b"1e-9",
    b"0..5",
    b".",
    b"..",
    b"..=",
    b"1_000",
    b"12km",
    b"\"",
    b"\"a\\\"b\"",
    b"\\",
    b"\\u{1F600}",
    b"'",
    b"'a'",
    b"re\"",
    b"f\"{x}\"",
    b":=",
    b":",
    b":>",
    b"=-",
    b"->",
    b"(",
    b")",
    b"{",
    b"}",
    b"[",
    b"]",
    b",",
    b"@lang",
    b"#test",
    b"$T",
    b"pair.1.2",
    b"x!",
    b"\xff",
    b"\xc3",
    b"\xc3\xa9",
    b"\xe2\x82",
    b"\0",
    b"`",
];

fn input_draw(random: &mut Random) -> Vec<u8> {
    if random.below(2) == 0 {
        let length = random.below(INPUT_LENGTH_MAX + 1);
        return (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
    }
    let count = random.below(PIECE_COUNT_MAX + 1);
    (0..count).flat_map(|_| PIECES[random.below(PIECES.len() as u64) as usize].iter().copied()).collect()
}

/// Every token's text concatenates to the input, starts never go back, and exactly the last token is `Eof`.
fn lossless_check(input: &[u8]) -> Result<(), String> {
    let tokens = lex(input);
    let joined: Vec<u8> = tokens.items(input).flat_map(|item| item.text.to_vec()).collect();
    if joined != input {
        return Err(format!("texts {joined:?} differ from input {input:?}"));
    }
    if tokens.kinds.len() != tokens.starts.len() || tokens.starts.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(format!("starts {:?} are not increasing for input {input:?}", tokens.starts));
    }
    let eof_count = tokens.kinds.iter().filter(|kind| **kind == TokenKind::Eof).count();
    if eof_count != 1 || tokens.kinds.last() != Some(&TokenKind::Eof) {
        return Err(format!("Eof is not the one last token for input {input:?}"));
    }
    Ok(())
}

#[test]
fn lex_lossless() {
    let test = SeededTest { target: "properties", name: "lex_lossless", seeds_full: 10_000, seeds_nightly: 1_000_000 };
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        lossless_check(&input_draw(&mut random))
    });
}
