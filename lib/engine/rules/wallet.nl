//! Money that adds up. A `Ledger` owns every wallet and changes them only by whole transactions, all of one or none of
//! it, each with the program's own reason. It keeps the last ones and what the wallets held before them, so the
//! balances can always be worked out again from the start.
//!
//! A save outlives the names in it. A reason, a wallet or a currency that a later version has not is `.none` in the
//! entries that named it, each entry stays, and what is left of it still leads to the balances of all that is left.
//!
//! ```nya
//! const Reason := union { quest: Quest; @implicit trade: shop.Trade(Item); };
//! let mut ledger: wallet.Ledger(Wallet, Currency, Reason) = .{};
//! _ = ledger.apply(.of(.mint(.{ to = .player, currency = .gold, amount = 50 }), .quest(.rats)))!;
//! ```
scope wallet;

const .{ convert, io, list, live, math, meta, text } := scope "std";
const error := scope "std/error";
const keyed := scope "std/keyed";

pub const TRANSFERS_MAX: u64 = 4;
/// How many transactions a ledger keeps before it folds the oldest into its base.
pub const ENTRIES_MAX: u64 = 64;
/// No ledger gets as far.
const SEQUENCE_MAX: u64 = u64.(1) << 62;
/// `verify` refuses a save that says more, so the number of one it takes always has a next one.
const SEQUENCE_SAVED_MAX: u64 = SEQUENCE_MAX / 2;

pub const Transfer := union(Wallet: type, Currency: type) {
    move: struct { from: Wallet; to: Wallet; currency: Currency; amount: s64; };
    /// Out of nothing: a reward, a sale to a shop.
    mint: struct { to: Wallet; currency: Currency; amount: s64; };
    /// Into nothing: a purchase, a tax.
    burn: struct { from: Wallet; currency: Currency; amount: s64; };
};

pub const Transaction := struct(Wallet: type, Currency: type, Reason: type) {
    transfers: list.Fixed(Transfer(Wallet, Currency), TRANSFERS_MAX) = .{};
    reason: Reason;
};

pub const Transaction.of := fn(
    transfer: Transfer($Wallet, $Currency),
    reason: $Reason,
) -> Transaction(Wallet, Currency, Reason) {
    let mut transaction: Transaction(Wallet, Currency, Reason) = .{ reason };
    _ = transaction.transfers.push(transfer);
    return transaction;
};

pub const Balances := fn(Wallet: type, Currency: type) -> type {
    return keyed.Keyed(Wallet, keyed.Keyed(Currency, s64));
};

/// Why a transaction did not happen, `transfer` its place in it.
pub const Refused := struct(Wallet: type, Currency: type) {
    transfer: u64 = 0;
    cause: union {
        nothing_to_transfer;
        /// Zero or negative.
        amount;
        same_wallet;
        cannot_pay: struct { wallet: Wallet; currency: Currency; held: s64; asked: s64; };
        overflow: struct { wallet: Wallet; currency: Currency; };
    };
};

/// A transfer as the ledger keeps it: each name by itself, so one that a later version has not costs only itself.
pub const Posted := struct(Wallet: type, Currency: type) {
    kind: enum { move; mint; burn; };
    /// `.none` for a mint, and for a wallet that is gone.
    from: ?Wallet = .none;
    /// `.none` for a burn, and for a wallet that is gone.
    to: ?Wallet = .none;
    /// `.none` for one that is gone.
    currency: ?Currency = .none;
    amount: s64;
};

const posted := fn(transfer: Transfer($Wallet, $Currency)) -> Posted(Wallet, Currency) {
    return switch transfer {
        case .move(moved): {
            .{
                kind = .move,
                from = .some(moved.from),
                to = .some(moved.to),
                currency = .some(moved.currency),
                amount = moved.amount,
            }
        };
        case .mint(minted): {
            .{ kind = .mint, to = .some(minted.to), currency = .some(minted.currency), amount = minted.amount }
        };
        case .burn(burned): {
            .{ kind = .burn, from = .some(burned.from), currency = .some(burned.currency), amount = burned.amount }
        };
    };
};

/// Whether it names no wallet that its kind has none of, as every one that a ledger wrote.
const Posted.is_formed := fn(transfer: *Posted($Wallet, $Currency)) -> b8 {
    return switch transfer.kind {
        case .move: { true };
        case .mint: { transfer.from is .none };
        case .burn: { transfer.to is .none };
    };
};

/// Whether every wallet and the currency it was made with are still there.
pub const Posted.is_whole := fn(transfer: *Posted($Wallet, $Currency)) -> b8 {
    let has_from := transfer.kind == .mint or transfer.from is .some(_);
    let has_to := transfer.kind == .burn or transfer.to is .some(_);
    return has_from and has_to and transfer.currency is .some(_);
};

const PostedAll := fn(Wallet: type, Currency: type) -> type {
    return list.Fixed(Posted(Wallet, Currency), TRANSFERS_MAX);
};

pub const Entry := struct(Wallet: type, Currency: type, Reason: type) {
    sequence: u64;
    transfers: PostedAll(Wallet, Currency) = .{};
    /// `.none` for one that is gone.
    reason: ?Reason = .none;
};

pub const Ledger := struct(Wallet: type, Currency: type, Reason: type) {
    balances: Balances(Wallet, Currency) = .{};
    /// What the wallets held before the oldest entry kept.
    base: Balances(Wallet, Currency) = .{};
    /// Oldest first.
    entries: list.Fixed(Entry(Wallet, Currency, Reason), ENTRIES_MAX) = .{};
    /// Of the last transaction, counted from 1.
    sequence_last: u64 = 0;
} requires sequence_last <= SEQUENCE_MAX;

pub const Ledger.balance := fn(
    ledger: *Ledger($Wallet, $Currency, $Reason),
    wallet: Wallet,
    currency: Currency,
) -> s64 {
    return ledger.balances[wallet][currency];
};

/// Applies all of `transaction` or none of it, and returns its sequence number.
pub const Ledger.apply := fn(
    ledger: *mut Ledger($Wallet, $Currency, $Reason),
    transaction: Transaction(Wallet, Currency, Reason),
) -> Result(u64, union { refused: Refused(Wallet, Currency); }) {
    let mut transfers: PostedAll(Wallet, Currency) = .{};
    for transfer in transaction.transfers {
        _ = transfers.push(posted(*transfer));
    }
    ledger.balances = folded(ledger.balances, transfers.view())!;
    if ledger.entries.count == ENTRIES_MAX {
        // It applied to these very balances once, so it does again.
        let oldest := ledger.entries.remove(0);
        ledger.base = switch folded(ledger.base, oldest.transfers.view()) {
            case .value(base): { base };
            case .error(_): { unreachable };
        };
    }
    ledger.sequence_last += 1;
    _ = ledger.entries.push(.{ sequence = ledger.sequence_last, transfers, reason = .some(transaction.reason) });
    return .value(ledger.sequence_last);
};

/// Worked on a copy, so a transfer refused halfway leaves nothing behind. A wallet or a currency that is gone has no
/// balance either, so leaving it out changes none of the others.
const folded := fn(
    balances: Balances($Wallet, $Currency),
    transfers: Slice(*Posted(Wallet, Currency)),
) -> Result(Balances(Wallet, Currency), union { refused: Refused(Wallet, Currency); }) {
    let mut after := balances;
    if transfers.count == 0 {
        return .error(.refused(.{ cause = .nothing_to_transfer }));
    }
    for position in 0 .. transfers.count {
        let transfer := &transfers[position];
        let amount := transfer.amount;
        if amount <= 0 {
            return .error(.refused(.{ transfer = position, cause = .amount }));
        }
        if transfer.from is .some(_) and transfer.from == transfer.to {
            return .error(.refused(.{ transfer = position, cause = .same_wallet }));
        }
        let .some(currency) := transfer.currency else {
            continue;
        };
        if let .some(wallet) := transfer.from {
            let held := after[wallet][currency];
            if held < amount {
                return .error(
                    .refused(
                        .{ transfer = position, cause = .cannot_pay(.{ wallet, currency, held, asked = amount }) },
                    ),
                );
            }
            after[wallet][currency] = held - amount;
        }
        if let .some(wallet) := transfer.to {
            let .value(sum) := math.add_checked(after[wallet][currency], amount) else {
                return .error(.refused(.{ transfer = position, cause = .overflow(.{ wallet, currency }) }));
            };
            after[wallet][currency] = sum;
        }
    }
    return .value(after);
};

pub const Corrupt := union {
    /// A base below zero.
    base;
    /// The entry whose number does not follow the one before, or the last number where none could be.
    sequence: u64;
    /// The entry that cannot be applied where it stands, or that no ledger writes.
    entry: u64;
    /// The balances are not what the entries lead to.
    balances;
};

/// Works the balances out again from the base, for a ledger read from a save and for a check while the program runs.
pub const Ledger.verify := fn(
    ledger: *Ledger($Wallet, $Currency, $Reason),
) -> Result(void, union { corrupt: Corrupt; }) {
    for (_, held) in ledger.base {
        for (_, amount) in *held {
            if *amount < 0 {
                return .error(.corrupt(.base));
            }
        }
    }
    let mut balances := ledger.base;
    if ledger.sequence_last < ledger.entries.count or ledger.sequence_last > SEQUENCE_SAVED_MAX {
        return .error(.corrupt(.sequence(ledger.sequence_last)));
    }
    let mut sequence := ledger.sequence_last - ledger.entries.count;
    for entry in ledger.entries {
        sequence += 1;
        if entry.sequence != sequence {
            return .error(.corrupt(.sequence(entry.sequence)));
        }
        for transfer in entry.transfers {
            if not transfer.is_formed() {
                return .error(.corrupt(.entry(sequence)));
            }
        }
        balances = switch folded(balances, entry.transfers.view()) {
            case .value(after): { after };
            case .error(_): { return .error(.corrupt(.entry(sequence))); };
        };
    }
    if balances != ledger.balances {
        return .error(.corrupt(.balances));
    }
};

/// `#12 burn 30 gold from player for .trade(...)`, and `(gone)` for a name that is.
pub const Entry.format := fn(
    entry: *Entry($Wallet, $Currency, $Reason),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires Wallet: Formattable and Currency: Formattable and Reason: Formattable
{
    out.write(f"#{entry.sequence}")!;
    let mut separator := " ";
    for transfer in entry.transfers {
        out.write(separator)!;
        separator = ", ";
        out.write(f"{keyed.name_of(transfer.kind)} {transfer.amount} ")!;
        name_write(out, transfer.currency)!;
        if transfer.kind != .mint {
            out.write(" from ")!;
            name_write(out, transfer.from)!;
        }
        if transfer.kind != .burn {
            out.write(" to ")!;
            name_write(out, transfer.to)!;
        }
    }
    out.write(" for ")!;
    name_write(out, entry.reason)!;
};

const name_write := fn(out: *mut io.Writer, name: ?$Name) -> Result(void, error.Error)
requires Name: Formattable
{
    if let .some(there) := name {
        out.write(f"{there}")!;
    } else {
        out.write("(gone)")!;
    }
};

const TRANSACTIONS: u64 = 0;
const ENTRIES_KEPT: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const Ledger.KIND: live.Kind = .{
    name = "ledger",
    numbers = .{ .{ name = "transactions" }, .{ name = "entries kept", bound = .overwrites } },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the ledger opens the object with `Ledger.KIND` and
/// keeps it beside the ledger, never inside it, calls this on its own thread after the last change of a frame and after
/// a load, and closes the object where the ledger ends.
pub const Ledger.show := fn(ledger: *Ledger($Wallet, $Currency, $Reason), object: live.Object) {
    context.live.set(object, TRANSACTIONS, ledger.sequence_last);
    context.live.capacity_set(object, ENTRIES_KEPT, ENTRIES_MAX);
    context.live.set(object, ENTRIES_KEPT, ledger.entries.count);
};

/// The kind of one wallet, a number for each currency: `const WALLET: live.Kind = wallet.kind_of(Currency);`.
pub const kind_of := fn(Currency: type) -> live.Kind
requires Currency: Enumeration and meta.values(Currency).count <= live.NUMBERS_MAX
{
    let currencies := meta.values(Currency);
    let .value(numbers) := meta.arena().push_slice(live.Number, currencies.count) else {
        meta.trap(.out_of_memory, "the numbers of a wallet");
    };
    for position in 0 .. currencies.count {
        numbers[position] = .{ name = keyed.name_of(currencies[position]) };
    }
    return .{ name = "wallet", numbers };
};

/// Writes what one wallet holds into an object of the kind `kind_of` made, held and closed as the one of `show`. One is
/// for a wallet somebody watches.
pub const Ledger.wallet_show := fn(ledger: *Ledger($Wallet, $Currency, $Reason), wallet: Wallet, object: live.Object) {
    for (currency, held) in ledger.balances[wallet] {
        context.live.set(object, keyed.position_of(currency), convert.saturate(u64, *held));
    }
};
