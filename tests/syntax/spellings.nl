//! Legal spellings that `nya format` rewrites, R-004, R-102, so that exposition.nl cannot hold them.
//! `spellings.formatted` beside it is what the formatter has to make of this file.
scope spellings;

const Point := struct { x: u32 = 0; y: u32 = 0; };

// A type before the literal, stated once or twice, and a field that repeats its name.
const typed := fn(x: u32, y: u32) -> u32 {
    let first: Point = .{ x = 1, y = 2 };
    let second: Point = Point.{ x = 3, y = 4 };
    let third := Point.{ x = x, y = y };
    return first.x+second.y*third.x;
};

// Hexadecimal digits in lower case, operators without spaces, a list on one line with a trailing comma.
const MASK := 0xdead_beef;
const SUM := 1+2*3;
const LIST := u32[3].{ 1, 2, 3, };

// A body, arguments and a list laid out by hand, and more than one blank between two words.
const wide   := fn(  first:u32,second : u32  )->u32{return first+second;};
const called := fn() -> u32 {
  return wide(
      1,
      2);
};

// A list too long for its line.
const LONG := u64[12].{ 1_000_000_000, 2_000_000_000, 3_000_000_000, 4_000_000_000, 5_000_000_000, 6_000_000_000, 7_000_000_000, 8_000_000_000, 9_000_000_000, 10, 11, 12 };
