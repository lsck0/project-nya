//! Ratings of players against each other: Elo, one number that moves after every game, and Glicko-2, which also knows
//! how sure it is and takes a whole period of games at once. The steps and names are those of Glickman, "Example of the
//! Glicko-2 system", 2013.
scope rating;

const .{ convert, math } := scope "std";

/// A player this many points ahead is expected to score ten to one.
const ELO_SCALE: f32 = 400.0;

const GLICKO_START: f64 = 1500.0;
/// From Glickman's scale to the one players see.
const GLICKO_SCALE: f64 = 173.7178;
/// What a new player has. Not to have played for long says no less of a player than never to have played.
const GLICKO_DEVIATION_NEW: f32 = 350.0;
const GLICKO_EPSILON: f64 = 0.000001;
const GLICKO_STEPS_MAX: u32 = 64;

pub const Elo := struct {
    rating: f32 = 1500.0;
    games: u32 = 0;
} requires math.is_finite(rating);

/// The score `player` is expected to make, 0 to 1.
pub const Elo.expected := fn(player: Elo, opponent: Elo) -> f32 {
    return 1.0 / (1.0 + math.pow(10.0, (opponent.rating - player.rating) / ELO_SCALE));
};

/// Moves both by one change, which is returned, so what one wins the other loses, but for how each sum rounds. `score`
/// is the player's: 1 won, 0.5 drawn, 0 lost. `most` is the K of the books, the most one game moves.
pub const Elo.update := fn(player: *mut Elo, opponent: *mut Elo, score: f32, most: f32 = 20.0) -> f32
requires score >= 0.0 and score <= 1.0 and most > 0.0 and math.is_finite(most)
{
    let change := most * (score - player.expected(*opponent));
    player.rating += change;
    opponent.rating -= change;
    player.games = math.add_saturate(player.games, 1);
    opponent.games = math.add_saturate(opponent.games, 1);
    return change;
};

/// The rating lies within two deviations of `rating` with 95% certainty.
pub const Glicko := struct {
    rating: f32 = 1500.0;
    deviation: f32 = GLICKO_DEVIATION_NEW;
    /// How much the player's strength swings.
    volatility: f32 = 0.06;
};

pub const Game := struct {
    opponent: Glicko;
    /// 1 won, 0.5 drawn, 0 lost.
    score: f32;
};

/// What a period changed and why.
pub const Period := struct {
    after: Glicko;
    /// The spread the games alone leave, `v` in the paper, 0 without games.
    variance: f64 = 0.0;
    /// How far the games alone would move the rating, `delta` in the paper.
    improvement: f64 = 0.0;
    /// How many steps the volatility took to settle.
    steps: u32 = 0;
};

const Glicko.mu := fn(player: Glicko) -> f64 {
    return (player.rating - GLICKO_START) / GLICKO_SCALE;
};

const Glicko.phi := fn(player: Glicko) -> f64 {
    return player.deviation / GLICKO_SCALE;
};

/// The points of a deviation `phi`, held at a new player's unless this one was above it already.
const Glicko.deviation_bounded := fn(player: Glicko, phi: f64) -> f32 {
    let most := math.max(player.deviation, GLICKO_DEVIATION_NEW);
    return math.min(convert.round_nearest(f32, phi * GLICKO_SCALE), most);
};

const Glicko.is_valid := fn(player: Glicko) -> b8 {
    return player.deviation > 0.0 and math.is_finite(player.deviation) and math.is_finite(player.rating);
};

/// How little a game against someone so uncertain says, `g` in the paper.
const certainty := fn(phi: f64) -> f64 {
    return 1.0 / math.sqrt(1.0 + 3.0 * phi * phi / (math.pi * math.pi));
};

const score_expected := fn(mu: f64, opponent: Glicko) -> f64 {
    return 1.0 / (1.0 + math.exp(-certainty(opponent.phi()) * (mu - opponent.mu())));
};

/// The score `player` is expected to make, 0 to 1.
pub const Glicko.expected := fn(player: Glicko, opponent: Glicko) -> f32 {
    return convert.round_nearest(f32, score_expected(player.mu(), opponent));
};

/// `player` after one rating period. Without games only the uncertainty grows, up to that of a new player. `restraint`,
/// `tau` in the paper, holds the volatility back, 0.3 to 1.2.
///
/// `invalid_game` is the first with a score outside [0, 1] or an opponent that is no rating. `too_far_apart` is a
/// period whose every opponent is so far off that its result says nothing an `f64` can hold.
pub const Glicko.update := fn(
    player: Glicko,
    games: Slice(*Game),
    restraint: f32 = 0.5,
) -> Result(Period, union { invalid_player; invalid_game: struct { index: u64; }; too_far_apart; not_settled; })
requires restraint > 0.0
{
    if not (player.is_valid() and player.volatility > 0.0 and math.is_finite(player.volatility)) {
        return .error(.invalid_player);
    }
    for index in 0 .. games.count {
        let score := games[index].score;
        if not (score >= 0.0 and score <= 1.0 and games[index].opponent.is_valid()) {
            return .error(.invalid_game(.{ index }));
        }
    }
    let mu := player.mu();
    let phi := player.phi();
    let sigma: f64 = player.volatility;
    if games.count == 0 {
        let deviation := player.deviation_bounded(math.sqrt(phi * phi + sigma * sigma));
        return .value(.{ after = .{ rating = player.rating, deviation, volatility = player.volatility } });
    }

    // Steps 3 and 4.
    let mut information: f64 = 0.0;
    let mut surprise: f64 = 0.0;
    for game in games {
        let weight := certainty(game.opponent.phi());
        let expected := score_expected(mu, game.opponent);
        information += weight * weight * expected * (1.0 - expected);
        surprise += weight * (game.score - expected);
    }
    let variance := 1.0 / information;
    let improvement := variance * surprise;
    // With room to spare, since `high` below is a logarithm rounded, whose power may land above what it was taken of.
    if not (math.is_finite(variance) and math.is_finite(improvement * improvement * 2.0)) {
        return .error(.too_far_apart);
    }

    // Step 5: the root of `f`, by the Illinois method between Glickman's two bounds.
    let start := math.ln(sigma * sigma);
    let tau: f64 = restraint;
    let excess := improvement * improvement - phi * phi - variance;
    let slope: Slope = .{ excess, spread = phi * phi + variance, start, tau };
    let mut low := start;
    let mut high := if excess > 0.0 {
        math.ln(excess)
    } else {
        let mut step: u32 = 1;
        while slope.at(start - convert.exact(f64, step) * tau) < 0.0 limit iterations GLICKO_STEPS_MAX {
            if step == GLICKO_STEPS_MAX {
                return .error(.not_settled);
            }
            step += 1;
        }
        start - convert.exact(f64, step) * tau
    };
    let mut at_low := slope.at(low);
    let mut at_high := slope.at(high);
    let mut steps: u32 = 0;
    while math.abs(high - low) > GLICKO_EPSILON limit iterations GLICKO_STEPS_MAX + 1 {
        if steps == GLICKO_STEPS_MAX {
            return .error(.not_settled);
        }
        steps += 1;
        let next := low + (low - high) * at_low / (at_high - at_low);
        let at_next := slope.at(next);
        if at_next * at_high <= 0.0 {
            low = high;
            at_low = at_high;
        } else {
            at_low /= 2.0;
        }
        high = next;
        at_high = at_next;
    }
    let volatility := math.exp(low / 2.0);

    // Steps 6 to 8.
    let widened := phi * phi + volatility * volatility;
    let deviation := 1.0 / math.sqrt(1.0 / widened + information);
    let rating := (mu + deviation * deviation * surprise) * GLICKO_SCALE + GLICKO_START;
    return .value(
        .{
            after = .{
                rating = convert.round_nearest(f32, rating),
                deviation = player.deviation_bounded(deviation),
                volatility = convert.round_nearest(f32, volatility),
            },
            variance,
            improvement,
            steps,
        },
    );
};

/// `f` in the paper, whose root is the logarithm of the new volatility squared.
const Slope := struct {
    /// `delta^2 - phi^2 - v`
    excess: f64;
    /// `phi^2 + v`
    spread: f64;
    start: f64;
    tau: f64;
};

const Slope.at := fn(slope: Slope, x: f64) -> f64 {
    let grown := math.exp(x);
    let sum := slope.spread + grown;
    // Divided before it is multiplied: the square of `sum` is infinite long before `sum` is.
    let pull := grown / sum * ((slope.excess - grown) / sum) / 2.0;
    return pull - (x - slope.start) / (slope.tau * slope.tau);
};
