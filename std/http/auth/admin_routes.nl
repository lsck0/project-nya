//! Administering accounts on routes: finding, disabling, helping out, and reading what happened.
//!
//! ```nya
//! const admin_routes := scope "std/http/auth/admin_routes"(.{
//!     accounts = this_thread_accounts,
//!     may_administer = fn(caller) { is_staff(caller) },
//! });
//! ```
//!
//! Without a program's own `may_administer` nobody may. Each route wants a proof not older than `answers.FRESH`, and
//! one that changes something `#auth.Confirmed`. It writes down who did what, and refuses an administrator their own
//! account, so nobody locks the last one out by a slip.
//!
//! Someone who lost their password gets codes for a new one, and someone who lost the second factor has it reset. Each
//! alone lets nobody in. An administrator who does both can, and the record and the owner's mail say so twice.
scope admin_routes(
    /// The accounts opened by the calling thread.
    accounts: fn() -> *people.Accounts,
    /// Whether the caller is one who may. An error refuses.
    may_administer: fn(caller: *auth.Caller) -> Result(b8, error.Error) = nobody,
);

const account := scope "std/accounts/account";
const answers := scope "std/http/auth/answers";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const error := scope "std/error";
const factor := scope "std/accounts/factor";
const http := scope "std/http";
const login := scope "std/accounts/login";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const people := scope "std/accounts/base";
const risk := scope "std/accounts/risk";
const session := scope "std/accounts/session";
const time := scope "std/time";
const .{ secret } := scope "std/text";

const Exchange := http.Exchange;

const nobody := fn(_: *auth.Caller) -> Result(b8, error.Error) {
    return false;
};

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := http.router("account administration", ROUTES);

/// Requirement: 403 for whoever `may_administer` does not know.
pub const Administrator := struct {};

pub const Administrator.Given := void;
pub const Administrator.Takes := auth.Caller;
pub const Administrator.decides_caller: b8 = true;

pub const Administrator.statuses := fn(_: *Administrator) -> Slice(*http.Status) {
    return .{ .forbidden };
};

pub const Administrator.meet := fn(
    _: *Administrator,
    exchange: *mut Exchange,
    caller: auth.Caller,
) -> Result(http.Met(void), error.Error) {
    if may_administer(&caller)! {
        return .value(.given(.{}));
    }
    return .value(
        http.refuse(exchange, .forbidden, "you may not administer accounts", .{ reason = "not an administrator" }),
    );
};

/// `.none` for the caller's own account, which another administrator has to touch.
const other_of := fn(caller: *auth.Caller, id: s64) -> Result(?callers.AccountId, error.Error) {
    let own := answers.account_of(caller)!;
    return .value(if s64.(own) == id { .none } else { .some(callers.AccountId.(id)) });
};

const OWN := "ask another administrator to touch your own account";
const MISSING := "there is no such account";

pub const AccountsQuery := struct {
    /// The last id of the page before.
    after: ?s64 = .none;
};

pub const AccountShown := struct {
    id: s64;
    name: String;
    created: time.Instant;
    /// Why nobody may sign in to it.
    disabled: ?String;
    has_email: b8;
};

/// `account.PAGE_COUNT_MAX` accounts, in the order they were made.
#http.Route.{
    method = .get,
    path = "/api/admin/accounts",
    query = AccountsQuery,
    response = Slice(*AccountShown),
    statuses = .{ .ok },
}
#auth.SignedIn.{ scopes = .some(.{ .admin }), within = answers.FRESH }
#Administrator.{}
const accounts_show := fn(exchange: *mut Exchange, asked: AccountsQuery) -> Result(http.Status, error.Error) {
    let after: ?callers.AccountId = if let .some(id) := asked.after { .some(callers.AccountId.(id)) } else { .none };
    let rows := account.list(accounts(), after, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(AccountShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{
            id = s64.(row.id),
            name = row.name,
            created = row.created,
            disabled = row.disabled,
            has_email = row.email is .some(_),
        };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

pub const DisableRequest := struct {
    /// Kept on record and shown to administrators.
    reason: String;
};

/// Ends every session of the account and lets nobody in.
#http.Route.{
    method = .post,
    path = "/api/admin/accounts/{id}/disable",
    request = DisableRequest,
    statuses = .{ .no_content, .conflict, .not_found, .unprocessable_content },
}
#auth.Confirmed.{ scopes = .{ .admin } }
#Administrator.{}
const account_disable := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    id: s64,
    sent: DisableRequest,
) -> Result(http.Status, error.Error) {
    let .some(other) := other_of(&caller, id)! else {
        return exchange.problem(.conflict, OWN);
    };
    if sent.reason.count == 0 {
        return exchange.invalid("reason", "say why, for whoever asks later");
    }
    let is_done := account.disable(accounts(), caller.facts().account, other, sent.reason)!;
    return if is_done { .no_content } else { exchange.problem(.not_found, MISSING) };
};

#http.Route.{
    method = .post,
    path = "/api/admin/accounts/{id}/enable",
    statuses = .{ .no_content, .conflict, .not_found },
}
#auth.Confirmed.{ scopes = .{ .admin } }
#Administrator.{}
const account_enable := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let .some(other) := other_of(&caller, id)! else {
        return exchange.problem(.conflict, OWN);
    };
    let is_done := account.enable(accounts(), caller.facts().account, other)!;
    return if is_done { .no_content } else { exchange.problem(.not_found, MISSING) };
};

pub const CodesMade := struct {
    #secret
    codes: Slice(*String);
};

/// Codes for someone who lost their password, to hand over once it is sure who they are. The account's own record shows
/// it and its owner has a mail. The person sets their password with one, so no administrator ever knows a password, and
/// a second factor is still asked for.
#http.Route.{
    method = .post,
    path = "/api/admin/accounts/{id}/recovery",
    response = CodesMade,
    statuses = .{ .ok, .conflict, .not_found },
}
#auth.Confirmed.{ scopes = .{ .admin }, second_factor = true }
#Administrator.{}
const account_recovery := fn(
    exchange: *mut Exchange,
    caller: auth.Caller,
    id: s64,
) -> Result(http.Status, error.Error) {
    let .some(other) := other_of(&caller, id)! else {
        return exchange.problem(.conflict, OWN);
    };
    if account.find(accounts(), other, exchange.memory)! is .none {
        return exchange.problem(.not_found, MISSING);
    }
    let drawn := factor.recovery_create(accounts(), caller.facts().account, other, .password, exchange.memory)!;
    let .some(made) := drawn else {
        return exchange.problem(.not_found, MISSING);
    };
    let codes := exchange.memory.push_uninitialized(String, made.count)!;
    for index in 0 .. made.count {
        codes[index] = made[index].reveal();
    }
    answers.secret_json(exchange, &CodesMade.{ codes })!;
    return .ok;
};

/// Takes the second factor off, for someone who lost it with its codes. It ends every session, and the owner has a
/// mail.
#http.Route.{
    method = .post,
    path = "/api/admin/accounts/{id}/second-factor/reset",
    statuses = .{ .no_content, .conflict, .not_found },
}
#auth.Confirmed.{ scopes = .{ .admin }, second_factor = true }
#Administrator.{}
const factor_reset := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let .some(other) := other_of(&caller, id)! else {
        return exchange.problem(.conflict, OWN);
    };
    let is_done := factor.reset(accounts(), caller.facts().account, other, exchange.memory)!;
    return if is_done { .no_content } else { exchange.problem(.not_found, "there is no second factor") };
};

pub const RecordShown := struct {
    at: time.Instant;
    /// `.none` for the program itself.
    actor: ?s64;
    action: model.Action;
    reason: String;
};

const SHOWN_MAX: u64 = 100;

#http.Route.{
    method = .get,
    path = "/api/admin/accounts/{id}/records",
    response = Slice(*RecordShown),
    statuses = .{ .ok },
}
#auth.SignedIn.{ scopes = .some(.{ .admin }), within = answers.FRESH }
#Administrator.{}
const records_show := fn(exchange: *mut Exchange, id: s64) -> Result(http.Status, error.Error) {
    let rows := account.records(accounts(), callers.AccountId.(id), SHOWN_MAX, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(RecordShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{ at = row.at, actor = row.actor, action = row.action, reason = row.reason };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

pub const LoginShown := struct {
    at: time.Instant;
    proof: callers.Proof;
    password: model.PasswordWas;
    verdict: risk.Verdict;
    /// What spoke against it, `.new_device .address_hot`.
    reasons: String;
    points: u32;
    has_opened: b8;
    address: String;
    agent: String;
};

/// The account's last attempts to sign in with how each was weighed. An address is kept for a week.
#http.Route.{
    method = .get,
    path = "/api/admin/accounts/{id}/logins",
    response = Slice(*LoginShown),
    statuses = .{ .ok },
}
#auth.SignedIn.{ scopes = .some(.{ .admin }), within = answers.FRESH }
#Administrator.{}
const logins_show := fn(exchange: *mut Exchange, id: s64) -> Result(http.Status, error.Error) {
    let rows := login.attempts(accounts(), callers.AccountId.(id), exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(LoginShown, rows.count)!;
    for index in 0 .. rows.count {
        let row := &rows[index];
        shown[index] = .{
            at = row.at,
            proof = row.proof,
            password = row.password,
            verdict = row.verdict,
            reasons = row.reasons,
            points = row.points,
            has_opened = row.has_opened,
            address = row.address,
            agent = row.agent,
        };
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

/// Forgets what counts against the account, for an owner whom an attacker's guesses keep waiting.
#http.Route.{ method = .post, path = "/api/admin/accounts/{id}/logins/clear", statuses = .{ .no_content, .not_found } }
#auth.Confirmed.{ scopes = .{ .admin } }
#Administrator.{}
const logins_clear := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let is_done := login.clear(accounts(), caller.facts().account, callers.AccountId.(id), exchange.memory)!;
    return if is_done { .no_content } else { exchange.problem(.not_found, MISSING) };
};

#http.Route.{ method = .delete, path = "/api/admin/accounts/{id}/sessions", statuses = .{ .no_content } }
#auth.Confirmed.{ scopes = .{ .admin } }
#Administrator.{}
const sessions_end := fn(_: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let other := callers.AccountId.(id);
    accounts().connection.transaction(
        fn[caller, other]() -> Result(void, error.Error) {
            if session.end_all(accounts(), other)! > 0 {
                people.record(accounts(), caller.facts().account, people.key_of(other), .session_ended)!;
            }
        },
    )!;
    return .no_content;
};
