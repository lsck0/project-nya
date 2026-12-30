//! Accounts' mail on routes: proving an address, and a new password by mail.
//!
//! ```nya
//! const mail_routes := scope "std/http/auth/mail_routes"(.{ accounts = this_thread_accounts, mailer = the_mailer });
//! ```
//!
//! Whoever asks for a new password is told the same whether the address is known or not. The mailer's thread looks and
//! sends, after the answer.
scope mail_routes(
    /// The accounts opened by the calling thread.
    accounts: fn() -> *people.Accounts,
    /// The program's one mailer.
    mailer: fn() -> *mail.Mailer,
    /// Where a form that names no page of its own goes on.
    landing: String = "/",
);

const account := scope "std/accounts/account";
const answers := scope "std/http/auth/answers";
const auth := scope "std/http/auth/signed_in";
const error := scope "std/error";
const http := scope "std/http";
const link := scope "std/accounts/link";
const mail := scope "std/http/auth/mail";
const meta := scope "std/meta";
const password := scope "std/accounts/password";
const people := scope "std/accounts/base";
const .{ secret } := scope "std/text";

const Exchange := http.Exchange;

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := http.router("account mail", ROUTES);

const step_of := fn(name: String, wanted: String) -> answers.Step {
    return .{ name, landing = wanted, otherwise = landing };
};

pub const EmailRequest := struct {
    #secret
    email: String;
    landing: String = "";
};

/// Mails a link that makes the address the account's, and tells the address it had. The account keeps that one until
/// the link is opened. The answer does not say that another account has the address.
#http.Route.{
    method = .post,
    path = "/api/email",
    request = EmailRequest,
    statuses = .{ .accepted, .see_other, .not_found, .too_many_requests, .service_unavailable, .unprocessable_content },
}
#auth.Confirmed.{}
#http.Throttle.{ per_minute = 3 }
const email_change := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: EmailRequest,
) -> Result(http.Status, error.Error) {
    let step := step_of("email", sent.landing);
    let id := answers.account_of(&caller)!;
    let .some(owner) := account.find(accounts(), id, exchange.memory)! else {
        return exchange.problem(.not_found, "the account is gone");
    };
    let begun := answers.while_live(
        accounts(),
        &caller,
        fn[exchange, id, sent]() { link.confirm_begin(accounts(), id, sent.email, exchange.memory) },
    )!;
    let .some(confirming) := begun else {
        return answers.signed_out(exchange);
    };
    let letter := switch confirming {
        case .letter(made): { made };
        case .malformed: {
            return answers.settle(exchange, step, exchange.invalid("email", "this is no email address"))!;
        };
        case .wait(left): {
            return answers.wait(exchange, left)!;
        };
    };
    if not mailer().letter(&letter) {
        return answers.busy(exchange)!;
    }
    if let .some(before) := owner.email and before != letter.to {
        _ = mailer().move_notice(before, owner.name, letter.to);
    }
    return answers.settle(exchange, step, .accepted)!;
};

pub const TokenRequest := struct {
    #secret
    token: String;
    landing: String = "";
};

/// Redeems a link that proves an address, for the account that asked for it. A page that finds nobody signed in lets
/// them sign in first and keeps the token meanwhile.
#http.Route.{
    method = .post,
    path = "/api/email/confirm",
    request = TokenRequest,
    statuses = .{ .no_content, .see_other, .conflict, .gone },
}
#auth.Confirmed.{}
#http.Throttle.{ per_minute = 20 }
const email_confirm := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    sent: TokenRequest,
) -> Result(http.Status, error.Error) {
    let step := step_of("email_confirm", sent.landing);
    let id := answers.account_of(&caller)!;
    let done := answers.while_live(
        accounts(),
        &caller,
        fn[exchange, id, sent]() { link.confirm(accounts(), id, sent.token, exchange.memory) },
    )!;
    let .some(confirmed) := done else {
        return answers.signed_out(exchange);
    };
    return switch confirmed {
        case .done(_): { answers.settle(exchange, step, .no_content)! };
        case .taken: {
            answers.refuse(exchange, step, .conflict, "another account has this address", "the address is taken")!
        };
        case .refused: { answers.refuse(exchange, step, .gone, "this link no longer works", "no such live link")! };
    };
};

/// Mails a link for a new password to the account that proved the address. 202 whatever came of it.
#http.Route.{
    method = .post,
    path = "/api/password/forgotten",
    request = EmailRequest,
    statuses = .{ .accepted, .see_other },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 5 }
const password_forgotten := fn(exchange: *mut Exchange, sent: EmailRequest) -> Result(http.Status, error.Error) {
    // Answered before anybody looks: a full queue is in the log, and saying so here would tell nothing useful.
    mailer().reset_ask(sent.email);
    return answers.settle(exchange, step_of("forgotten", sent.landing), .accepted)!;
};

pub const ResetRequest := struct {
    #secret
    token: String;
    #secret
    password: String;
    landing: String = "";
};

/// Sets a new password by a mailed link. It ends every session and opens none.
#http.Route.{
    method = .post,
    path = "/api/password/reset",
    request = ResetRequest,
    statuses = .{ .no_content, .see_other, .forbidden, .conflict, .gone, .service_unavailable, .unprocessable_content },
}
#http.Anyone.{}
#http.Throttle.{ per_minute = 10 }
const password_reset := fn(exchange: *mut Exchange, sent: ResetRequest) -> Result(http.Status, error.Error) {
    let step := step_of("reset", sent.landing);
    let typed := password.Typed.(sent.password);
    return switch link.reset(accounts(), sent.token, typed, exchange.memory)! {
        case .done(_): { answers.settle(exchange, step, .no_content)! };
        case .password_refused(why): { answers.account_refused(exchange, step, why)! };
        case .refused: { answers.refuse(exchange, step, .gone, "this link no longer works", "no such live link")! };
    };
};
