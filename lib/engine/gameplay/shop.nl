//! A shop: what it sells and buys, for how much, how many are left and when more come. A trade is one transaction of a
//! ledger and one change of an inventory, and both happen or neither.
//!
//! ```nya
//! const SMITH := shop.Shop(Item, Currency).create(.gold, OFFERS)!;
//! let mut shelves := SMITH.shelves();
//! let customer: shop.Customer(...) = .{ ledger = &mut ledger, wallet = .player, bag = &mut bag, catalog = &CATALOG };
//! _ = shelves.buy(&SMITH, .sword, 1, customer)!;
//! ```
scope shop;

const .{ convert, live, math, types } := scope "std";
const inventory := scope "engine/gameplay/inventory";
const keyed := scope "std/keyed";
const wallet := scope "engine/rules/wallet";

pub const RESTOCK_MAX_S: f32 = 86400.0;

pub const Stock := union {
    endless;
    limited: struct {
        count: u32;
        /// How long until one more is on the shelf, 0 for never.
        restock_s: f32 = 0.0;
    };
};

pub const Offer := struct {
    /// What a customer pays, `.none` where the shop does not sell it.
    buy_price: ?s64 = .none;
    /// What a customer gets, `.none` where the shop does not buy it.
    sell_price: ?s64 = .none;
    stock: Stock = .endless;
};

pub const Problem := union {
    /// Zero or negative.
    price;
    /// Neither sold nor bought.
    not_traded;
    /// Pays more than it asks, so a customer would trade in circles for money.
    sells_back_for_more;
    restock;
};

@opaque
pub const Shop := struct(Item: type, Currency: type) {
    currency: Currency;
    /// `.none` for an item it does not trade.
    offers: keyed.Keyed(Item, ?Offer);
};

pub const Shop.create := fn(
    currency: $Currency,
    offers: keyed.Keyed($Item, ?Offer),
) -> Result(Shop(Item, Currency), union { invalid: struct { item: String; problem: Problem; }; }) {
    for (item, traded) in offers {
        if let .some(offer) := *traded and let .some(problem) := offer.problem() {
            return .error(.invalid(.{ item = keyed.name_of(item), problem }));
        }
    }
    return .value(.{ currency, offers });
};

const Offer.problem := fn(offer: Offer) -> ?Problem {
    if offer.buy_price.or(1) <= 0 or offer.sell_price.or(1) <= 0 {
        return .some(.price);
    }
    if offer.buy_price is .none and offer.sell_price is .none {
        return .some(.not_traded);
    }
    if offer.sell_price.or(0) > offer.buy_price.or(s64.maximum) {
        return .some(.sells_back_for_more);
    }
    if let .limited(stock) := offer.stock and not (stock.restock_s >= 0.0 and stock.restock_s <= RESTOCK_MAX_S) {
        return .some(.restock);
    }
    return .none;
};

pub const Shop.offer := fn(shop: *Shop($Item, $Currency), item: Item) -> ?Offer {
    return shop.offers[item];
};

pub const Shelf := struct {
    /// `.none` while nothing was bought or sold, which is as many as the offer says. So an item a later version limits
    /// starts full, in an old save too.
    count: ?u32 = .none;
    /// Since the last one came. In `f64`, since near a day an `f32` has steps of 1/128 s and a short tick would be
    /// lost.
    elapsed_s: f64 = 0.0;
} requires elapsed_s >= 0.0 and math.is_finite(elapsed_s);

/// What is left in a shop, the part that is saved. A document has it by the items' names, so a new version may trade
/// other things.
pub const Shelves := struct(Item: type) {
    items: keyed.Keyed(Item, Shelf) = .{};
};

/// Full, as the shop opens.
pub const Shop.shelves := fn(shop: *Shop($Item, $Currency)) -> Shelves(Item) {
    let mut shelves: Shelves(Item) = .{};
    for (item, offer) in shop.offers {
        if let .some(.{ stock = .limited(stock), .. }) := *offer {
            shelves.items[item].count = .some(stock.count);
        }
    }
    return shelves;
};

/// Why money moved, in the ledger's own entries. A program marks a variant of its reasons for it,
/// `@implicit trade: shop.Trade(Item);`.
pub const Trade := struct(Item: type) {
    item: Item;
    count: u32;
    is_sale: b8;
};

pub const Customer := struct(Item: type, slot_count: u64, Wallet: type, Currency: type, Reason: type) {
    ledger: *mut wallet.Ledger(Wallet, Currency, Reason);
    wallet: Wallet;
    bag: *mut inventory.Inventory(Item, slot_count);
    catalog: *inventory.Catalog(Item);
};

/// The money leaves the customer's wallet, the goods go into the inventory. Returns the ledger's sequence number.
pub const Shelves.buy := fn(
    shelves: *mut Shelves($Item),
    shop: *Shop(Item, $Currency),
    item: Item,
    count: u32,
    customer: Customer(Item, $slot_count, $Wallet, Currency, $Reason),
) -> Result(
    u64,
    union {
        not_sold;
        sold_out: struct { left: u32; };
        price_overflow;
        no_room: inventory.NoRoom;
        refused: wallet.Refused(Wallet, Currency);
    },
)
requires types.converts(Trade(Item), Reason) and count > 0
{
    let offer := shop.offers[item].or_error(.not_sold)!;
    let price := offer.buy_price.or_error(.not_sold)!;
    let left := switch offer.stock {
        case .limited(stock): { shelves.items[item].count.or(stock.count) };
        case .endless: { u32.maximum };
    };
    if left < count {
        return .error(.sold_out(.{ left }));
    }
    let amount := math.multiply_checked(price, count).or_error(.price_overflow)!;
    // The goods first and on a copy, since a ledger's entry is not taken back.
    let mut bag := *customer.bag;
    bag.add(customer.catalog, item, count)!;
    let trade: Reason = Trade(Item).{ item, count, is_sale = false };
    let sequence := customer.ledger.apply(
        .of(.burn(.{ from = customer.wallet, currency = shop.currency, amount }), trade),
    )!;
    *customer.bag = bag;
    if offer.stock is .limited(_) {
        shelves.items[item].count = .some(left - count);
    }
    return .value(sequence);
};

/// The goods leave the inventory, the money comes into the wallet, and what was sold is on the shelf for the next.
pub const Shelves.sell := fn(
    shelves: *mut Shelves($Item),
    shop: *Shop(Item, $Currency),
    item: Item,
    count: u32,
    customer: Customer(Item, $slot_count, $Wallet, Currency, $Reason),
) -> Result(
    u64,
    union {
        not_bought;
        price_overflow;
        too_few: struct { held: u64; };
        refused: wallet.Refused(Wallet, Currency);
    },
)
requires types.converts(Trade(Item), Reason) and count > 0
{
    let offer := shop.offers[item].or_error(.not_bought)!;
    let price := offer.sell_price.or_error(.not_bought)!;
    let amount := math.multiply_checked(price, count).or_error(.price_overflow)!;
    let mut bag := *customer.bag;
    bag.remove(item, count)!;
    let trade: Reason = Trade(Item).{ item, count, is_sale = true };
    let sequence := customer.ledger.apply(
        .of(.mint(.{ to = customer.wallet, currency = shop.currency, amount }), trade),
    )!;
    *customer.bag = bag;
    if let .limited(stock) := offer.stock {
        let shelf := &mut shelves.items[item];
        shelf.count = .some(math.add_saturate(shelf.count.or(stock.count), count));
    }
    return .value(sequence);
};

/// Restocks. A full shelf saves up no time, so the clock for the next one starts when one is bought.
pub const Shelves.tick := fn(shelves: *mut Shelves($Item), shop: *Shop(Item, $Currency), delta_s: f32)
requires delta_s >= 0.0 and math.is_finite(delta_s)
{
    for (item, shelf) in &mut shelves.items {
        let .some(.{ stock = .limited(stock), .. }) := shop.offers[item] else {
            *shelf = .{};
            continue;
        };
        let left := shelf.count.or(stock.count);
        if stock.restock_s == 0.0 or left >= stock.count {
            shelf.elapsed_s = 0.0;
            continue;
        }
        let elapsed_s := shelf.elapsed_s + delta_s;
        let due := convert.saturate(u32, math.floor(elapsed_s / stock.restock_s));
        let restocked := math.min(due, stock.count - left);
        shelf.count = .some(left + restocked);
        shelf.elapsed_s = if left + restocked == stock.count {
            0.0
        } else {
            math.max(0.0, elapsed_s - convert.round_nearest(f64, restocked) * stock.restock_s)
        };
    }
};

const ON_SHELVES: u64 = 0;
const SOLD_OUT: u64 = 1;
const RESTOCKING: u64 = 2;
/// What `context.live` shows of it, see `show`.
pub const SHELVES: live.Kind = .{
    name = "shop shelves",
    numbers = .{ .{ name = "on the shelves" }, .{ name = "items sold out" }, .{ name = "items restocking" } },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the shelves opens the object with `SHELVES` and
/// keeps it beside the shelves, never inside them, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the shelves end.
pub const Shelves.show := fn(shelves: *Shelves($Item), shop: *Shop(Item, $Currency), object: live.Object) {
    let mut count: u64 = 0;
    let mut sold_out: u64 = 0;
    let mut restocking: u64 = 0;
    for (item, shelf) in shelves.items {
        let .some(.{ stock = .limited(stock), .. }) := shop.offers[item] else {
            continue;
        };
        let left := shelf.count.or(stock.count);
        count += left;
        if left == 0 {
            sold_out += 1;
        }
        if stock.restock_s > 0.0 and left < stock.count {
            restocking += 1;
        }
    }
    context.live.set(object, ON_SHELVES, count);
    context.live.set(object, SOLD_OUT, sold_out);
    context.live.set(object, RESTOCKING, restocking);
};
