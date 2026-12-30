//! The letters of an account and the thread that sends them, over whatever sends the program's mail.
//!
//! ```nya
//! let mut mailer := mail.Mailer.create(.{
//!     origin = "https://rooms.example",
//!     product = "Rooms",
//!     post = .{ state = meta.any(&smtp), send = smtp_send },
//!     reset_begin = fn(address, memory) { link.reset_begin(this_thread_accounts(), address, memory) },
//! })!;
//! defer mailer.destroy();
//! ```
//!
//! A request only queues its letter, so how long a mail server takes tells nobody whether an address has an account.
//! The queue is bounded: while the mail server is away, letters are refused and counted, and the program goes on.
//!
//! `Folder` sends into a directory instead, for a machine without a mail server.
scope mail;

const arena := scope "std/arena";
const error := scope "std/error";
const file := scope "std/file";
const html := scope "std/html";
const link := scope "std/accounts/link";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const people := scope "std/accounts/base";
const storage := scope "std/memory";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const url := scope "std/url";

/// Letters that wait at one time.
pub const QUEUE_CAPACITY: u32 = 32;
const TEXT_BYTES_MAX: u64 = 254;
const TOKEN_BYTES_MAX: u64 = 64;

/// One mail, whole. Its texts hold a link that opens an account, so it is not printed anywhere.
#secret
@not(Formattable)
pub const Mail := struct {
    to: String;
    subject: String;
    text: String;
    html: html.Safe;
};

/// What sends it. Called on the mailer's thread, one mail at a time. An error's text is logged and must not hold the
/// address.
pub const Post := struct {
    state: meta.Any;
    send: fn(state: meta.Any, mail: *Mail, memory: *mut arena.Arena) -> Result(void, error.Error);
};

pub const Options := struct {
    /// Where the links lead, `https://rooms.example`, no path and no slash behind it. `http` only for this very
    /// machine. It is never taken from a request, whose `Host` its sender chooses.
    origin: String;
    product: String;
    post: Post;
    /// Looks for the account of an address someone asks a new password for. Called on the mailer's thread, so it opens
    /// that thread's own `Accounts` and gives them to `link.reset_begin`.
    reset_begin: fn(address: String, memory: *mut arena.Arena) -> Result(?link.Letter, error.Error);
    /// Pages of the program that read the token behind `#token=` and post it on, since a mail program that looks at
    /// each link with a GET must not spend it. A browser sends nobody what stands behind the `#`, so no log has it.
    confirm_page: String = "/email/confirm";
    reset_page: String = "/password/reset";
};

const Kind := enum u8 {
    confirm;
    reset;
    /// To the address an account is about to leave.
    move_notice;
    login_code;
    factor_failed;
    factor_reset;
    recovery_drawn;
    password_guessed;
    /// Nothing to send yet: someone asked for a new password, for the address in `to`.
    reset_asked;
};

const Short := struct(CAPACITY: u64) {
    bytes: u8[CAPACITY] = .{};
    count: u64 = 0;
};

const Short.of := fn($CAPACITY: u64, source: String) -> ?Short(CAPACITY) {
    if source.count > CAPACITY {
        return .none;
    }
    let mut short: Short(CAPACITY) = .{ count = source.count };
    storage.copy(short.bytes[0 .. source.count], source.bytes());
    return .some(short);
};

const Short.text := fn(short: *Short($CAPACITY)) -> String {
    return text.from_utf8(short.bytes[0 .. short.count]).or("");
};

/// It holds its texts itself, since the request that queued it is long over when it is sent.
#secret
@not(Formattable)
const Queued := struct {
    kind: Kind;
    to: Short(TEXT_BYTES_MAX);
    name: Short(TEXT_BYTES_MAX);
    /// The address moved to, for a notice.
    other: Short(TEXT_BYTES_MAX);
    token: Short(TOKEN_BYTES_MAX);
    minutes: s64;
};

const MAILER: live.Kind = .{
    name = "account mailer",
    numbers = .{
        .{ name = "waiting", unit = .count, bound = .refuses },
        .{ name = "sent", unit = .count },
        .{ name = "failed", unit = .count },
        .{ name = "refused", unit = .count },
    },
};
const MAILER_WAITING := 0;
const MAILER_SENT := 1;
const MAILER_FAILED := 2;
const MAILER_REFUSED := 3;

@synchronizes
pub const Mailer := struct {
    options: Options;
    letters: thread.Channel(Queued);
    /// Counts the places left, so that nobody waits for one.
    places: thread.Semaphore;
    /// Of these, the ones left for what strangers ask, so that they leave room for the others.
    asks: thread.Semaphore;
    sender: thread.Thread;
    /// The `context.allocator` of `create`, and that of the sender's thread, which only this thread may push into.
    owner: *mut arena.Arena;
    memory: *mut arena.Child;
    object: live.Object;
};

/// `options` outlive the mailer. What they allocate from `context.allocator` on the mailer's thread, as a connection
/// opened there does, stays until the arena that is `context.allocator` here is reset.
pub const Mailer.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Mailer, error.Error)
requires origin_is_valid(options.origin)
{
    let letters := thread.Channel.create(Queued, QUEUE_CAPACITY, .{ name = "account mail" }, site)!;
    defer(.error) letters.destroy();
    let places := thread.Semaphore.create(.{ count = QUEUE_CAPACITY, name = "account mail places" }, site)!;
    defer(.error) places.destroy();
    let asks := thread.Semaphore.create(.{ count = QUEUE_CAPACITY / 2, name = "account mail asks" }, site)!;
    defer(.error) asks.destroy();
    let object := context.live.open(&MAILER, options.product, site);
    defer(.error) _ = context.live.close(object);
    context.live.capacity_set(object, MAILER_WAITING, QUEUE_CAPACITY);
    let owner := context.allocator;
    let memory := owner.child(site)!;
    defer(.error) memory.destroy();
    let sender := thread.start(
        .{ name = "account mail", context = context.for_thread(.{ allocator = .some(&mut memory.memory) }) },
        fn[options, letters, places, asks, object]() {
            // Until the mailer is destroyed.
            while let .some(letter) := letters.receive() limit none {
                context.live.subtract(object, MAILER_WAITING, 1);
                places.post();
                if letter.kind == .reset_asked {
                    asks.post();
                    reset_send(&options, &letter, object);
                } else {
                    letter_send(&options, &letter, object);
                }
            }
        },
        site,
    )!;
    return Mailer.{ options, letters, places, asks, sender, owner, memory, object };
};

/// Sends what is queued, then ends the thread. For the thread that made the mailer.
#resource.Release
pub const Mailer.destroy := fn(mailer: *mut Mailer) {
    mailer.letters.close();
    mailer.sender.join();
    mailer.owner.adopt(mailer.memory);
    mailer.letters.destroy();
    mailer.places.destroy();
    mailer.asks.destroy();
    _ = context.live.close(mailer.object);
};

/// `https://` and a name, or plain HTTP to this machine and nothing that only starts like it.
pub const origin_is_valid := fn(origin: String) -> b8 {
    let .value(parsed) := url.parse(origin) else {
        return false;
    };
    let parts := parsed.parts();
    let is_bare := parts.path.count == 0 and parts.query is .none and not parts.has_userinfo and
        not text.contains(origin, "#");
    let is_here := parts.host == "localhost" or parts.host == "127.0.0.1" or parts.host == "::1";
    return is_bare and (parts.scheme == .https or (parts.scheme == .http and is_here));
};

/// Queues a letter of `std/accounts/link`. False where the queue is full: nothing was sent, and the link in it is dead
/// weight that the next one replaces.
pub const Mailer.letter := fn(mailer: *Mailer, letter: *link.Letter) -> b8 {
    let kind: Kind = switch letter.purpose {
        case .email_confirm: { .confirm };
        case .password_reset: { .reset };
        case .login_code: { .login_code };
    };
    return mailer.queue(kind, letter.to, letter.name, "", letter.token.reveal(), letter.life);
};

/// Sends a link for a new password to whoever has `address`, if somebody does. It only queues, and does the same for
/// every address, so neither its answer nor its time tells whether one is known.
pub const Mailer.reset_ask := fn(mailer: *Mailer, address: String) {
    if not mailer.asks.wait_for(time.seconds(0)) {
        context.live.add(mailer.object, MAILER_REFUSED, 1);
        log.count("accounts.mail.refused", 1);
        log.warn("a wish for a new password was dropped, too many wait");
        return;
    }
    if not mailer.queue(.reset_asked, address, "", "", "", time.seconds(0)) {
        mailer.asks.post();
    }
};

/// `Options.notice` of `std/accounts`: `notice = fn(notice) { the_mailer().notice(notice) }`.
pub const Mailer.notice := fn(mailer: *Mailer, notice: *people.Notice) -> b8 {
    let kind: Kind = switch notice.kind {
        case .login_code: { .login_code };
        case .second_factor_failed: { .factor_failed };
        case .second_factor_reset: { .factor_reset };
        case .recovery_drawn: { .recovery_drawn };
        case .password_guessed: { .password_guessed };
    };
    return mailer.queue(kind, notice.to, notice.name, "", notice.code, notice.life);
};

/// Tells the address an account has that someone wants to move it to `other`.
pub const Mailer.move_notice := fn(mailer: *Mailer, to: String, name: String, other: String) -> b8 {
    return mailer.queue(.move_notice, to, name, other, "", time.seconds(0));
};

const Mailer.queue := fn(
    mailer: *Mailer,
    kind: Kind,
    to: String,
    name: String,
    other: String,
    token: String,
    life: time.Duration,
) -> b8 {
    let made := queued_of(kind, to, name, other, token, life);
    if made is .none or not mailer.places.wait_for(time.seconds(0)) {
        context.live.add(mailer.object, MAILER_REFUSED, 1);
        log.count("accounts.mail.refused", 1);
        log.warn("an account mail was not queued", .{ kind, is_full = made is .some(_) });
        return false;
    }
    let .some(letter) := made else {
        return false;
    };
    context.live.add(mailer.object, MAILER_WAITING, 1);
    // A place was taken for it, so it does not wait.
    return mailer.letters.send(letter) is .value(_);
};

const queued_of := fn(
    kind: Kind,
    to: String,
    name: String,
    other: String,
    token: String,
    life: time.Duration,
) -> ?Queued {
    return .some(
        .{
            kind,
            to = Short.of(TEXT_BYTES_MAX, to)?,
            name = Short.of(TEXT_BYTES_MAX, name)?,
            other = Short.of(TEXT_BYTES_MAX, other)?,
            token = Short.of(TOKEN_BYTES_MAX, token)?,
            minutes = life.nanoseconds() / 60000000000,
        },
    );
};

const reset_send := fn(options: *Options, asked: *Queued, object: live.Object) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let found := switch options.reset_begin(asked.to.text(), memory) {
        case .value(letter): { letter };
        case .error(failure): {
            context.live.failed(object, "an account could not be looked up");
            log.warn("a wish for a new password failed", .{ failure });
            return;
        };
    };
    let .some(letter) := found else {
        return;
    };
    if let .some(whole) := queued_of(.reset, letter.to, letter.name, "", letter.token.reveal(), letter.life) {
        letter_send(options, &whole, object);
    }
};

const letter_send := fn(options: *Options, letter: *Queued, object: live.Object) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    @trace("accounts.mail.send") {
        let sent := switch mail_of(options, letter, memory) {
            case .value(whole): { options.post.send(options.post.state, &whole, memory) };
            case .error(failure): { .error(failure) };
        };
        switch sent {
            case .value(_): {
                context.live.add(object, MAILER_SENT, 1);
                log.count("accounts.mail.sent", 1);
                log.info("an account mail was sent", .{ kind = letter.kind });
            };
            // Neither the address nor the link, which are personal and a key.
            case .error(failure): {
                context.live.add(object, MAILER_FAILED, 1);
                context.live.failed(object, "a mail could not be sent");
                log.count("accounts.mail.failed", 1);
                log.warn("an account mail could not be sent", .{ kind = letter.kind, failure });
            };
        }
    }
};

const Wording := struct {
    subject: String;
    before: String;
    /// Empty for a letter without a link.
    page: String;
    after: String;
};

const wording_of := fn(
    options: *Options,
    letter: *Queued,
    memory: *mut arena.Arena,
) -> Result(Wording, arena.OutOfMemory) {
    let product := options.product;
    let minutes := letter.minutes;
    return switch letter.kind {
        case .reset_asked: { unreachable("`reset_send` makes a letter of it") };
        case .confirm: {
            .value(
                .{
                    subject = arena.print(memory, f"Confirm your email address for {product}")!,
                    before = arena.print(
                        memory,
                        f"Open this link to confirm that this address belongs to your {product} account:",
                    )!,
                    page = options.confirm_page,
                    after = arena.print(
                        memory,
                        f"It works once, within {minutes} minutes. If you did not ask for it, ignore this message.",
                    )!,
                },
            )
        };
        case .reset: {
            .value(
                .{
                    subject = arena.print(memory, f"Set a new {product} password")!,
                    before = arena.print(
                        memory,
                        f"Open this link to choose a new password for your {product} account:",
                    )!,
                    page = options.reset_page,
                    after = arena.print(
                        memory,
                        f"It works once, within {minutes} minutes, and a new password signs out every session. If you did not ask for it, ignore this message and your password stays as it is.",
                    )!,
                },
            )
        };
        case .move_notice: {
            .value(
                .{
                    subject = arena.print(memory, f"Your {product} email address is about to change")!,
                    before = arena.print(
                        memory,
                        f"Someone signed in to your {product} account asked to move its email address from this one to {letter.other.text()}. It moves once the link sent there is opened.",
                    )!,
                    page = "",
                    after = "If that was you, there is nothing to do. If not, change your password now, which signs out every session.",
                },
            )
        };
        case .login_code: {
            .value(
                .{
                    subject = arena.print(memory, f"Your {product} sign in code")!,
                    before = arena.print(
                        memory,
                        f"Someone with your password is signing in to your {product} account from a new place. If that is you, enter this code there: {letter.token.text()}",
                    )!,
                    page = "",
                    after = arena.print(
                        memory,
                        f"It works once, within {minutes} minutes. If that is not you, tell nobody the code and change your password now.",
                    )!,
                },
            )
        };
        case .factor_failed: {
            .value(
                .{
                    subject = arena.print(memory, f"Wrong codes for your {product} account")!,
                    before = arena.print(
                        memory,
                        f"Someone who has your {product} password typed several wrong codes of your second factor. They did not get in.",
                    )!,
                    page = "",
                    after = "If that was not you, change your password now.",
                },
            )
        };
        case .factor_reset: {
            .value(
                .{
                    subject = arena.print(memory, f"Your {product} second factor was taken away")!,
                    before = arena.print(
                        memory,
                        f"An administrator of {product} took the second factor off your account and signed out every session.",
                    )!,
                    page = "",
                    after = "If you did not ask for that, tell them at once.",
                },
            )
        };
        case .password_guessed: {
            .value(
                .{
                    subject = arena.print(memory, f"Many failed sign ins at your {product} account")!,
                    before = arena.print(
                        memory,
                        f"Within a day very many attempts to sign in to your {product} account had a wrong password. You hear of this once a day at most.",
                    )!,
                    page = "",
                    after = "A long password that you use nowhere else holds. A passkey or a second factor keeps out even someone who has it.",
                },
            )
        };
        case .recovery_drawn: {
            .value(
                .{
                    subject = arena.print(memory, f"New recovery codes for your {product} account")!,
                    before = arena.print(
                        memory,
                        f"An administrator of {product} drew codes that set a new password for your account.",
                    )!,
                    page = "",
                    after = "If you did not ask for that, tell them at once.",
                },
            )
        };
    };
};

const mail_of := fn(options: *Options, letter: *Queued, memory: *mut arena.Arena) -> Result(Mail, error.Error) {
    let wording := wording_of(options, letter, memory)!;
    let name := letter.name.text();
    if wording.page.count == 0 {
        return Mail.{
            to = letter.to.text(),
            subject = wording.subject,
            text = arena.print(memory, f"Hello {name},\n\n{wording.before}\n\n{wording.after}\n")!,
            html = html"<!doctype html>\n<p>Hello {name},</p>\n<p>{wording.before}</p>\n<p>{wording.after}</p>\n",
        };
    }
    let token := url.percent_encode(memory, letter.token.text())!;
    let address := arena.print(memory, f"{options.origin}{wording.page}#token={token}")!;
    // The options' fault. The text holds the token, so the error says nothing of it.
    let parsed := url.parse(address).map_error(
        fn(_) error.create(.address_malformed, "the origin and the page of a mail's link make no URL"),
    )!;
    return Mail.{
        to = letter.to.text(),
        subject = wording.subject,
        text = arena.print(memory, f"Hello {name},\n\n{wording.before}\n\n{address}\n\n{wording.after}\n")!,
        html = html"<!doctype html>\n<p>Hello {name},</p>\n<p>{wording.before}</p>\n<p><a href=\"{parsed}\">{address}</a></p>\n<p>{wording.after}</p>\n",
    };
};

/// Mails as files, the newest `kept` of them, readable by this user alone. For a developer's machine: a real person's
/// mail does not belong there.
pub const Folder := struct {
    path: String;
    kept: u64 = 64;
};

pub const Folder.post := fn(folder: *Folder) -> Post
requires folder.kept > 0
{
    return .{ state = meta.any(folder), send = folder_send };
};

const BOUNDARY := "nya-account-mail";

const folder_send := fn(state: meta.Any, mail: *Mail, memory: *mut arena.Arena) -> Result(void, error.Error) {
    let .some(folder) := meta.cast(Folder, state) else {
        unreachable("`Folder.post` sets the state");
    };
    // A line break in either would start a header of the sender's choice.
    for header in .{ mail.to, mail.subject } {
        for byte in header.bytes() {
            if text.is_control(*byte) {
                return .error(error.create(.header_malformed, "a mail's header holds a control character"));
            }
        }
    }
    file.Directory.create(folder.path, .{ is_private = true })!;
    let head := f"To: {mail.to}\r\nSubject: {mail.subject}\r\nMIME-Version: 1.0\r\n";
    let kind := f"Content-Type: multipart/alternative; boundary=\"{BOUNDARY}\"\r\n\r\n";
    let plain := f"--{BOUNDARY}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{mail.text}\r\n";
    let page := f"--{BOUNDARY}\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{mail.html}\r\n--{BOUNDARY}--\r\n";
    let whole := text.join_array(memory, .{ head, kind, plain, page })!;
    let number := (context.clock.now() - time.EPOCH).nanoseconds();
    // Named by time, so a listing is in order and a restart overwrites none.
    file.write(arena.print(memory, f"{folder.path}/{number:0>20}.eml")!, whole, .{ is_private = true })!;
    return folder_trim(folder, memory)!;
};

const folder_trim := fn(folder: *Folder, memory: *mut arena.Arena) -> Result(void, error.Error) {
    loop limit none {
        let listed := file.Directory.open(folder.path, memory)!;
        let mut mails: u64 = 0;
        let mut oldest := "";
        for entry in listed.entries() {
            let .value(name) := entry else {
                continue;
            };
            if text.ends_with(name, ".eml") {
                mails += 1;
                if oldest.count == 0 or name < oldest {
                    oldest = name;
                }
            }
        }
        if mails <= folder.kept {
            return;
        }
        file.remove(arena.print(memory, f"{folder.path}/{oldest}")!)!;
    }
};
