//! A page that reloads itself when its files changed, while a program is written.
//!
//! ```nya
//! pub const SITE := http.routers("site", .{ API, WEB.router, http.live_reload(WEB) });
//! ```
//!
//! The page carries `<script src="/livereload.js"></script>`. It holds a websocket open, and the server says on it what
//! the files are now: a page that comes back to other files loads them. The files stand in the program, so they change
//! when it is built and started again. In a release the router is empty, and the script a 404.
scope livereload;

const build := scope "std/build";
const error := scope "std/error";
const file := scope "std/file";
const http := scope "std/http";
const list := scope "std/list";
const meta := scope "std/meta";
const route := scope "std/http/route";
const router := scope "std/http/router";
const sockets := scope "std/http/sockets";
const static := scope "std/http/static";
const websocket := scope "std/http/websocket";

const IS_PRESENT: b8 = build.mode == .debug or build.mode == .dev;

const SCRIPT := file.embed("livereload.js");

const Page := struct {
    fingerprint: u64;
};

const Page.open := fn(page: *mut Page, socket: *mut sockets.Socket) -> Result(void, error.Error) {
    socket.send_text(f"{page.fingerprint:x}")!;
};

const Page.message := fn(_: *mut Page, _: *mut sockets.Socket, _: websocket.Message) -> Result(void, error.Error) {};

pub const live_reload := fn($bundle: static.Static) -> router.Router {
    const ENTRIES := if IS_PRESENT { entries_of(bundle.fingerprint) } else { .{} };
    return .{ name = "livereload", entries = ENTRIES };
};

const entries_of := fn($fingerprint: u64) -> Slice(*router.Entry) {
    let call := fn(position: u64, step: route.Step, exchange: *mut http.Exchange) -> ?http.Status {
        if not (step is .handle) {
            return .none;
        }
        if position == 0 {
            return .some(script_answer(exchange));
        }
        let status := switch sockets.upgrade(exchange, Page.{ fingerprint }) {
            case .value(status): { status };
            case .error(failure): { exchange.failed(failure) };
        };
        return .some(status);
    };
    let mut entries := list.DynamicArray(router.Entry).create(meta.arena());
    let script := route.information_of("/livereload.js", .{ .ok }, "The page's end of the live reload");
    let socket := route.information_of("/livereload", sockets.UPGRADE_STATUSES, "Says what the files are now");
    let is_kept := entries.push(.{ information = script, router = "livereload", position = 0, call }) is .value(_)
        and entries.push(.{ information = socket, router = "livereload", position = 1, call }) is .value(_);
    if not is_kept {
        meta.trap(.out_of_memory, "no memory to lay out the live reload");
    }
    return router.ordered(entries.items);
};

const script_answer := fn(exchange: *mut http.Exchange) -> http.Status {
    if let .error(failure) := exchange.response.view(SCRIPT, .javascript) {
        return exchange.failed(failure);
    }
    route.header_put(exchange, "Cache-Control", "no-store");
    return .ok;
};
