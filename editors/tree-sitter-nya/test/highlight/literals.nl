scope literals;

const query := sql"a {x}";
//                 ^ string
//                   ^ punctuation.special
//                     ^ punctuation.special
const point := Point.{ .x = 1, y = 2 };
//                      ^ variable.member
//                             ^ variable.member
const axis := .x;
//             ^ constant
const .{ println as say } := scope "std/io";
//       ^ variable.member
//               ^ keyword
