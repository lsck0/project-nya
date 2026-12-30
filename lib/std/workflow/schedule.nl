//! When something runs again and again: every so long, or at the minutes a cron line names, in UTC.
scope schedule;

const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const time := scope "std/time";

pub const CRON_BYTES_MAX: u64 = 255;

/// The widest gap of a line that ever matches is forty years: 29 February on one weekday, over a century that is no leap
/// year.
const HORIZON_DAYS: s64 = 366 * 40;

pub const Schedule := union {
    never;
    every: time.Duration;
    /// Five fields, minute hour day month weekday, as `Cron.parse` reads them.
    cron: String;
};

pub const ScheduleError := union {
    cron: CronError;
    /// Shorter than a second.
    too_often;
};

/// `.none` for `never`, and for a line that matches no day there is.
pub const Schedule.next := fn(when: *Schedule, after: time.Instant) -> Result(?time.Instant, ScheduleError) {
    return switch when {
        case .never: { .value(.none) };
        case .every(gap): {
            if *gap < time.seconds(1) { .error(.too_often) } else { .value(after.add_checked(*gap)) }
        };
        case .cron(source): {
            switch Cron.parse(*source) {
                case .value(cron): { .value(cron.next(after)) };
                case .error(wrong): { .error(.cron(wrong)) };
            }
        };
    };
};

/// The first time after `now` that lies whole gaps after `last`: what was missed is left out, and the grid stays.
pub const grid_next := fn(last: time.Instant, gap: time.Duration, now: time.Instant) -> ?time.Instant
requires gap.nanoseconds() > 0
{
    let behind := now.since(last).or(.{}).nanoseconds();
    let gaps := behind / gap.nanoseconds() + 1;
    let .value(ahead) := math.multiply_checked(gaps, gap.nanoseconds()) else {
        return .none;
    };
    return last.add_checked(time.nanoseconds(ahead));
};

/// One bit for each value a field matches.
pub const Cron := struct {
    minutes: u64 = 0;
    hours: u64 = 0;
    days: u64 = 0;
    months: u64 = 0;
    /// Sunday is bit 0.
    weekdays: u64 = 0;
    /// Neither day field starts with `*`, so a day matches on either and not only on both, as Vixie's cron has it.
    is_either_day: b8 = false;
};

pub const CronError := struct {
    /// The byte of the line.
    offset: u64;
    expected: String;
};

pub const CronError.format := fn(wrong: *CronError, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"byte {wrong.offset}: expected {wrong.expected}")!;
};

const Cursor := struct {
    bytes: Slice(*u8);
    position: u64 = 0;
};

const Cursor.is_at := fn(cursor: *Cursor, byte: u8) -> b8 {
    return cursor.position < cursor.bytes.count and cursor.bytes[cursor.position] == byte;
};

const Cursor.is_at_gap := fn(cursor: *Cursor) -> b8 {
    return cursor.is_at(' ') or cursor.is_at('\t');
};

const Cursor.take := fn(cursor: *mut Cursor, byte: u8) -> b8 {
    let is_there := cursor.is_at(byte);
    cursor.position += if is_there { 1 } else { 0 };
    return is_there;
};

const Cursor.gap_skip := fn(cursor: *mut Cursor) {
    while cursor.is_at_gap() limit iterations CRON_BYTES_MAX {
        cursor.position += 1;
    }
};

const Cursor.wrong := fn(cursor: *Cursor, expected: String) -> CronError {
    return .{ offset = cursor.position, expected };
};

/// A number of at most three digits, so nothing overflows.
const Cursor.number := fn(cursor: *mut Cursor) -> Result(u64, CronError) {
    let start := cursor.position;
    let mut value: u64 = 0;
    while cursor.position < cursor.bytes.count and cursor.position - start < 3 limit iterations 3 {
        let byte := cursor.bytes[cursor.position];
        if not text.is_digit(byte) {
            break;
        }
        value = value * 10 + (byte - '0');
        cursor.position += 1;
    }
    if cursor.position == start {
        return .error(cursor.wrong("a number"));
    }
    return .value(value);
};

/// `*`, `a`, `a-b`, each with `/step`, and lists of them. `a/step` goes from `a` to the field's end.
const Cursor.field := fn(cursor: *mut Cursor, lowest: u64, highest: u64) -> Result(u64, CronError) {
    let mut bits: u64 = 0;
    loop limit iterations CRON_BYTES_MAX {
        let at := cursor.position;
        let mut first := lowest;
        let mut last := highest;
        let mut is_one := false;
        if not cursor.take('*') {
            first = cursor.number()!;
            is_one = not cursor.take('-');
            last = if is_one { first } else { cursor.number()! };
        }
        let mut step: u64 = 1;
        if cursor.take('/') {
            step = cursor.number()!;
            if step == 0 {
                return .error(cursor.wrong("a step of at least 1"));
            }
            last = if is_one { highest } else { last };
        }
        if first < lowest or last > highest or first > last {
            return .error(.{ offset = at, expected = "values inside the field's range, the smaller first" });
        }
        let mut value := first;
        while value <= last limit iterations 60 {
            bits |= u64.(1) << value;
            value += step;
        }
        if not cursor.take(',') {
            return .value(bits);
        }
    }
};

pub const Cron.parse := fn(source: String) -> Result(Cron, CronError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    if source.count > CRON_BYTES_MAX {
        return .error(.{ offset = CRON_BYTES_MAX, expected = "at most 255 bytes" });
    }
    const LOWEST: u64[5] = .{ 0, 0, 1, 1, 0 };
    const HIGHEST: u64[5] = .{ 59, 23, 31, 12, 7 };
    let mut fields: u64[5] = .{};
    let mut starts_open: b8[5] = .{};
    cursor.gap_skip();
    for index in u64.(0) .. 5 {
        starts_open[index] = cursor.is_at('*');
        fields[index] = cursor.field(LOWEST[index], HIGHEST[index])!;
        if cursor.position < cursor.bytes.count and not cursor.is_at_gap() {
            return .error(cursor.wrong("a space after the field"));
        }
        cursor.gap_skip();
    }
    if cursor.position < cursor.bytes.count {
        return .error(cursor.wrong("the end after five fields"));
    }
    return .value(
        .{
            minutes = fields[0],
            hours = fields[1],
            days = fields[2],
            months = fields[3],
            // 7 is Sunday too.
            weekdays = (fields[4] | (fields[4] >> 7)) & 0x7F,
            is_either_day = not starts_open[2] and not starts_open[4],
        },
    );
};

const has := fn(bits: u64, value: u64) -> b8 {
    return ((bits >> value) & 1) == 1;
};

const Cron.is_day := fn(cron: *Cron, date: time.Date) -> b8 {
    let is_month_day := has(cron.days, date.day);
    // `Weekday` counts from Monday.
    let is_weekday := has(cron.weekdays, (u64.(meta.enum_value(date.weekday())) + 1) % 7);
    let is_day := if cron.is_either_day { is_month_day or is_weekday } else { is_month_day and is_weekday };
    return is_day and has(cron.months, date.month);
};

/// The first matching minute that begins after `after`, `.none` where none ever comes.
pub const Cron.next := fn(cron: *Cron, after: time.Instant) -> ?time.Instant {
    let minute := time.minutes(1);
    let into := math.rem_floor(after.since(time.EPOCH).or(.{}).nanoseconds(), minute.nanoseconds());
    let first := after.add_checked(minute - time.nanoseconds(into))?.utc();
    for ahead in 0 .. HORIZON_DAYS {
        let date := first.date.add_days(ahead);
        if not cron.is_day(date) {
            continue;
        }
        // The first day begins at its own time of day, the others at midnight.
        let from_hour: u8 = if ahead == 0 { first.time.hour } else { 0 };
        for hour in from_hour .. 24 {
            if not has(cron.hours, hour) {
                continue;
            }
            let from_minute: u8 = if ahead == 0 and hour == first.time.hour { first.time.minute } else { 0 };
            for minute_of_hour in from_minute .. 60 {
                if has(cron.minutes, minute_of_hour) {
                    return time.Civil.{ date, time = .{ hour, minute = minute_of_hour } }.utc();
                }
            }
        }
    }
    return .none;
};
