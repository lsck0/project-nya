//! Moments, lengths of time and the calendar, R-372. Everything here is a value: `std/clock` reads the time, so a
//! simulation decides what it is. `std/time/zone` knows local time and `std/time/rate` when to try again.
//!
//! ```nya
//! let timeout := time.milliseconds(1500);
//! let day := time.Date.{ year = 2024, month = 2, day = 29 }.add_months(12); // 2025-02-28
//! io.println(f"{context.clock.now()} {timeout}"); // 2026-09-20T14:03:11.25Z 1.5s
//! ```
scope time;

const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

const PER_MICROSECOND: s64 = 1000;
const PER_MILLISECOND: s64 = 1000000;
const PER_SECOND: s64 = 1000000000;
const PER_MINUTE: s64 = 60 * PER_SECOND;
const PER_HOUR: s64 = 60 * PER_MINUTE;

const SECONDS_PER_DAY: s64 = 86400;

/// A signed number of nanoseconds, up to 292 years either way. Arithmetic that leaves that range traps, and so do
/// `seconds` and the like: a length or a moment that came from outside the program goes through the functions that end
/// in `_checked`, which say when it does not fit, or `_saturate`, which take the nearest that does, as in
/// `time.seconds(1).multiply_saturate(told)`.
pub const Duration := struct {
    count: s64 = 0;
};

/// Nanoseconds since 1970-01-01T00:00:00Z without leap seconds, from 1677-09-21 to 2262-04-11.
pub const Instant := struct {
    count: s64 = 0;
};

pub const EPOCH: Instant = .{};

pub const nanoseconds := fn(count: s64) -> Duration {
    return .{ count };
};

pub const microseconds := fn(count: s64) -> Duration {
    return .{ count = count * PER_MICROSECOND };
};

pub const milliseconds := fn(count: s64) -> Duration {
    return .{ count = count * PER_MILLISECOND };
};

pub const seconds := fn(count: s64) -> Duration {
    return .{ count = count * PER_SECOND };
};

pub const minutes := fn(count: s64) -> Duration {
    return .{ count = count * PER_MINUTE };
};

pub const hours := fn(count: s64) -> Duration {
    return .{ count = count * PER_HOUR };
};

pub const Duration.nanoseconds := fn(duration: Duration) -> s64 {
    return duration.count;
};

pub const Duration.milliseconds := fn(duration: Duration) -> f64 {
    return convert.round_nearest(f64, duration.count) / 1000000.0;
};

pub const Duration.seconds := fn(duration: Duration) -> f64 {
    return convert.round_nearest(f64, duration.count) / 1000000000.0;
};

/// To the nearest nanosecond, `.none` where that does not fit.
pub const Duration.from_seconds := fn(count: f64) -> ?Duration {
    let .some(whole) := convert.checked(s64, math.round(count * 1000000000.0)) else {
        return .none;
    };
    return .some(.{ count = whole });
};

pub const Duration.(_ + _) := fn(left: Duration, right: Duration) -> Duration {
    return .{ count = left.count + right.count };
};

pub const Duration.(_ - _) := fn(left: Duration, right: Duration) -> Duration {
    return .{ count = left.count - right.count };
};

pub const Duration.(-_) := fn(duration: Duration) -> Duration {
    return .{ count = -duration.count };
};

pub const Duration.(_ * _) := fn(duration: Duration, factor: s64) -> Duration {
    return .{ count = duration.count * factor };
};

pub const Duration.compare := fn(left: *Duration, right: *Duration) -> Order {
    return left.count.compare(&right.count);
};

pub const Instant.(_ + _) := fn(instant: Instant, duration: Duration) -> Instant {
    return .{ count = instant.count + duration.count };
};

pub const Instant.(_ - _) := fn(instant: Instant, duration: Duration) -> Instant {
    return .{ count = instant.count - duration.count };
};

pub const Instant.(_ - _) := fn(left: Instant, right: Instant) -> Duration {
    return .{ count = left.count - right.count };
};

pub const Instant.compare := fn(left: *Instant, right: *Instant) -> Order {
    return left.count.compare(&right.count);
};

/// The sum, or `.none` where it does not fit.
pub const Instant.add_checked := fn(instant: Instant, duration: Duration) -> ?Instant {
    let .value(count) := math.add_checked(instant.count, duration.count) else {
        return .none;
    };
    return .some(.{ count });
};

/// The sum, or the nearest there is where it does not fit.
pub const Instant.add_saturate := fn(instant: Instant, duration: Duration) -> Instant {
    return .{ count = math.add_saturate(instant.count, duration.count) };
};

/// Seconds since 1970 and the nanoseconds past them, as a file system keeps a time. One no `Instant` reaches, past the
/// year 2262 or before 1677, is the nearest there is, so a file from elsewhere with a wrong time ends no program.
pub const Instant.from_unix := fn(second_count: s64, past_second: s64 = 0) -> Instant {
    let whole := math.multiply_saturate(second_count, PER_SECOND);
    return .{ count = math.add_saturate(whole, past_second) };
};

/// The difference, or `.none` where it does not fit.
pub const Instant.subtract_checked := fn(instant: Instant, duration: Duration) -> ?Instant {
    let .value(count) := math.subtract_checked(instant.count, duration.count) else {
        return .none;
    };
    return .some(.{ count });
};

pub const Instant.subtract_checked := fn(left: Instant, right: Instant) -> ?Duration {
    let .value(count) := math.subtract_checked(left.count, right.count) else {
        return .none;
    };
    return .some(.{ count });
};

/// The difference, or the nearest there is where it does not fit.
pub const Instant.subtract_saturate := fn(instant: Instant, duration: Duration) -> Instant {
    return .{ count = math.subtract_saturate(instant.count, duration.count) };
};

pub const Instant.subtract_saturate := fn(left: Instant, right: Instant) -> Duration {
    return .{ count = math.subtract_saturate(left.count, right.count) };
};

/// How long ago `earlier` was, `.none` where it is later or the time between does not fit.
pub const Instant.since := fn(instant: Instant, earlier: Instant) -> ?Duration {
    return if instant < earlier { .none } else { instant.subtract_checked(earlier) };
};

/// The sum, or `.none` where it does not fit.
pub const Duration.add_checked := fn(left: Duration, right: Duration) -> ?Duration {
    let .value(count) := math.add_checked(left.count, right.count) else {
        return .none;
    };
    return .some(.{ count });
};

/// The sum, or the nearest there is where it does not fit.
pub const Duration.add_saturate := fn(left: Duration, right: Duration) -> Duration {
    return .{ count = math.add_saturate(left.count, right.count) };
};

/// The difference, or `.none` where it does not fit.
pub const Duration.subtract_checked := fn(left: Duration, right: Duration) -> ?Duration {
    let .value(count) := math.subtract_checked(left.count, right.count) else {
        return .none;
    };
    return .some(.{ count });
};

/// The difference, or the nearest there is where it does not fit.
pub const Duration.subtract_saturate := fn(left: Duration, right: Duration) -> Duration {
    return .{ count = math.subtract_saturate(left.count, right.count) };
};

/// The product, or `.none` where it does not fit.
pub const Duration.multiply_checked := fn(duration: Duration, factor: s64) -> ?Duration {
    let .value(count) := math.multiply_checked(duration.count, factor) else {
        return .none;
    };
    return .some(.{ count });
};

/// The product, or the nearest there is where it does not fit.
pub const Duration.multiply_saturate := fn(duration: Duration, factor: s64) -> Duration {
    return .{ count = math.multiply_saturate(duration.count, factor) };
};

/// `1h2m3.5s`, `1.5ms`, `-20ns`, `0s`: exact, and read back by `Duration.parse`.
pub const Duration.format := fn(
    duration: *Duration,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    if duration.count == 0 {
        return out.write("0s");
    }
    let mut magnitude := math.bits(duration.count);
    if duration.count < 0 {
        magnitude = 0 -% magnitude;
        out.write("-")!;
    }
    if magnitude < 1000 {
        return out.write(f"{magnitude}ns");
    }
    if magnitude < 1000000 {
        fraction_write(out, magnitude / 1000, magnitude % 1000, 3)!;
        return out.write("us");
    }
    if magnitude < 1000000000 {
        fraction_write(out, magnitude / 1000000, magnitude % 1000000, 6)!;
        return out.write("ms");
    }
    let whole := magnitude / 1000000000;
    if whole >= 3600 {
        out.write(f"{whole / 3600}h")!;
    }
    if whole / 60 % 60 > 0 {
        out.write(f"{whole / 60 % 60}m")!;
    }
    if whole % 60 > 0 or magnitude % 1000000000 > 0 {
        fraction_write(out, whole % 60, magnitude % 1000000000, 9)!;
        out.write("s")!;
    }
};

/// `whole`, then as few of the fraction's `digits` as are exact.
const fraction_write := fn(out: *mut io.Writer, whole: u64, fraction: u64, digits: u64) -> Result(void, error.Error) {
    out.write(f"{whole}")!;
    if fraction == 0 {
        return;
    }
    let mut kept := digits;
    let mut shown := fraction;
    while shown % 10 == 0 limit iterations 9 {
        shown /= 10;
        kept -= 1;
    }
    out.write(f".{shown:0>{kept}}")!;
};

/// What was wrong, each with the byte the wrong field starts at.
pub const ParseError := union {
    truncated: u64;
    expected_digit: u64;
    expected_separator: u64;
    month_range: u64;
    day_range: u64;
    hour_range: u64;
    minute_range: u64;
    second_range: u64;
    /// A 60th second, which an `Instant` cannot name.
    leap_second: u64;
    /// More digits than nanoseconds.
    fraction_too_long: u64;
    expected_offset: u64;
    offset_range: u64;
    day_name: u64;
    /// The named weekday is not that date's.
    weekday_mismatch: u64;
    month_name: u64;
    expected_gmt: u64;
    /// One of the two older forms RFC 9110 names, which nothing sends today.
    obsolete_format: u64;
    expected_unit: u64;
    /// A moment or a length that does not fit.
    out_of_range: u64;
    trailing_bytes: u64;
};

/// Reads what `format` writes: numbers each with a unit, `h`, `m`, `s`, `ms`, `us` or `ns`, smaller than the one
/// before.
pub const Duration.parse := fn(source: String) -> Result(Duration, ParseError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    let is_negative := cursor.take('-');
    let mut total: s128 = 0;
    let mut unit_last: s128 = s128.(PER_HOUR) + 1;
    loop limit iterations 7 {
        let start := cursor.at;
        let mut value: s128 = cursor.number(12)!;
        let mut scale: s128 = 1;
        if cursor.take('.') {
            let fraction_start := cursor.at;
            while let .some(digit) := cursor.digit() limit none {
                if cursor.at - fraction_start > 13 {
                    return .error(.fraction_too_long(start));
                }
                value = value * 10 + digit;
                scale *= 10;
            }
            if cursor.at == fraction_start {
                return .error(cursor.missing(.expected_digit(fraction_start)));
            }
        }
        let unit_start := cursor.at;
        let .some(unit) := cursor.unit() else {
            return .error(cursor.missing(.expected_unit(unit_start)));
        };
        if unit >= unit_last {
            return .error(.expected_unit(unit_start));
        }
        unit_last = unit;
        if math.rem_truncate(value * unit, scale) != 0 {
            return .error(.fraction_too_long(start));
        }
        total += math.div_truncate(value * unit, scale);
        if cursor.at == cursor.bytes.count {
            break;
        }
    }
    let .some(count) := convert.checked(s64, if is_negative { -total } else { total }) else {
        return .error(.out_of_range(0));
    };
    return Duration.{ count };
};

// The calendar: the Gregorian one, carried back before its start as ISO 8601 does.

pub const YEAR_MAX: s32 = 9999;

/// A day of the years 0 to 9999. `Date.checked` builds one from numbers nobody has looked at yet.
pub const Date := struct {
    year: s32 = 1970;
    month: u8 = 1;
    day: u8 = 1;
};

pub const TimeOfDay := struct {
    hour: u8 = 0;
    minute: u8 = 0;
    second: u8 = 0;
    nanosecond: u32 = 0;
};

/// A date and a time as a clock on a wall shows them, in whatever zone the wall is.
pub const Civil := struct {
    date: Date = .{};
    time: TimeOfDay = .{};
};

pub const Weekday := enum u8 {
    monday;
    tuesday;
    wednesday;
    thursday;
    friday;
    saturday;
    sunday;
};

pub const is_leap_year := fn(year: s32) -> b8 {
    return math.rem_floor(year, 400) == 0 or (math.rem_floor(year, 4) == 0 and math.rem_floor(year, 100) != 0);
};

pub const days_in_month := fn(year: s32, month: u8) -> u8
requires month >= 1 and month <= 12
{
    return switch month {
        case 2: { if is_leap_year(year) { 29 } else { 28 } };
        case 4, 6, 9, 11: { 30 };
        case _: { 31 };
    };
};

pub const Date.checked := fn(year: s32, month: u8, day: u8) -> ?Date {
    let date: Date = .{ year, month, day };
    return if date.is_valid() { .some(date) } else { .none };
};

pub const Date.is_valid := fn(date: Date) -> b8 {
    return date.year >= 0
        and date.year <= YEAR_MAX
        and date.month >= 1
        and date.month <= 12
        and date.day >= 1
        and date.day <= days_in_month(date.year, date.month);
};

pub const TimeOfDay.is_valid := fn(moment: TimeOfDay) -> b8 {
    return moment.hour < 24 and moment.minute < 60 and moment.second < 60 and moment.nanosecond < 1000000000;
};

pub const Date.compare := fn(left: *Date, right: *Date) -> Order {
    return left.days().compare(&right.days());
};

// Days are counted from 0000-03-01 less one era of 400 years, so that a leap day ends its year and no count is
// negative.
const DAYS_TO_EPOCH: s64 = 719468 + 146097;
const DAYS_MIN: s64 = -719528;
const DAYS_MAX: s64 = 2932896;

/// Days since 1970-01-01.
pub const Date.days := fn(date: Date) -> s64
requires date.is_valid()
{
    let month := u64.(date.month);
    let year := convert.exact(u64, date.year) + (if month <= 2 { 399 } else { 400 });
    let era := year / 400;
    let year_of_era := year % 400;
    let month_from_march := if month > 2 { month - 3 } else { month + 9 };
    let day_of_year := (153 * month_from_march + 2) / 5 + date.day - 1;
    let day_of_era := year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    return convert.exact(s64, era * 146097 + day_of_era) - DAYS_TO_EPOCH;
};

pub const Date.from_days := fn(days: s64) -> Date
requires days >= DAYS_MIN and days <= DAYS_MAX
{
    let (year, month, day) := civil_of(days);
    return .{ year, month, day };
};

/// Also for the days of the year -1 that belong to a week of the year 0.
const civil_of := fn(days: s64) -> (s32, u8, u8) {
    let count := convert.exact(u64, days + DAYS_TO_EPOCH);
    let era := count / 146097;
    let day_of_era := count % 146097;
    let year_of_era := (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year := day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march := (5 * day_of_year + 2) / 153;
    let day := day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month := if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    let year := era * 400 + year_of_era + (if month <= 2 { 1 } else { 0 });
    return (convert.exact(s32, year) - 400, convert.exact(u8, month), convert.exact(u8, day));
};

pub const Date.weekday := fn(date: Date) -> Weekday {
    // 1970-01-01 was a Thursday.
    let .some(weekday) := Weekday.from_value(math.rem_floor(date.days() + 3, 7)) else {
        unreachable("a remainder of 7 is a day of the week");
    };
    return weekday;
};

/// From 1.
pub const Date.day_of_year := fn(date: Date) -> u32 {
    return convert.exact(u32, date.days() - Date.{ year = date.year }.days()) + 1;
};

pub const IsoWeek := struct {
    /// The year that holds the week's Thursday, so the first days of January may belong to the year before.
    year: s32;
    /// 1 to 53.
    week: u8;
};

pub const Date.iso_week := fn(date: Date) -> IsoWeek {
    let days := date.days();
    let (year, month, day) := civil_of(days - math.rem_floor(days + 3, 7) + 3);
    let mut day_of_year := u64.(day) - 1;
    for before in 1 .. month {
        day_of_year += days_in_month(year, before);
    }
    return .{ year, week = convert.exact(u8, day_of_year / 7) + 1 };
};

/// Traps when the result leaves the years 0 to 9999, as `add_months` does.
pub const Date.add_days := fn(date: Date, days: s64) -> Date {
    return Date.from_days(date.days() + days);
};

/// The same day of another month, or that month's last day where it has no such day.
pub const Date.add_months := fn(date: Date, months: s32) -> Date
requires date.is_valid()
{
    let index := s64.(date.year) * 12 + date.month - 1 + months;
    let year := convert.exact(s32, math.div_floor(index, 12));
    assert year >= 0 and year <= YEAR_MAX;
    let month := convert.exact(u8, math.rem_floor(index, 12)) + 1;
    return .{ year, month, day = math.min(date.day, days_in_month(year, month)) };
};

pub const Date.end_of_month := fn(date: Date) -> Date {
    return .{ year = date.year, month = date.month, day = days_in_month(date.year, date.month) };
};

/// What a clock in UTC shows at `instant`.
pub const Instant.utc := fn(instant: Instant) -> Civil {
    return instant.at_offset(0);
};

/// What a clock `offset_seconds` ahead of UTC shows at `instant`, also where that is past what an `Instant` spans.
pub const Instant.at_offset := fn(instant: Instant, offset_seconds: s32) -> Civil {
    let shown := math.div_floor(instant.count, PER_SECOND) + offset_seconds;
    let of_day := convert.exact(u64, math.rem_floor(shown, SECONDS_PER_DAY));
    return .{
        date = Date.from_days(math.div_floor(shown, SECONDS_PER_DAY)),
        time = .{
            hour = convert.exact(u8, of_day / 3600),
            minute = convert.exact(u8, of_day / 60 % 60),
            second = convert.exact(u8, of_day % 60),
            nanosecond = convert.exact(u32, math.rem_floor(instant.count, PER_SECOND)),
        },
    };
};

/// The moment a clock in UTC shows `civil`, or `.none` outside the years an `Instant` spans.
pub const Civil.utc := fn(civil: Civil) -> ?Instant {
    return civil.at_offset(0);
};

/// The moment a clock `offset_seconds` ahead of UTC shows `civil`.
pub const Civil.at_offset := fn(civil: Civil, offset_seconds: s32) -> ?Instant {
    let since_epoch := s128.(civil.seconds_since_epoch() - offset_seconds);
    let .some(count) := convert.checked(s64, since_epoch * PER_SECOND + civil.time.nanosecond) else {
        return .none;
    };
    return .some(.{ count });
};

/// As if the clock ran in UTC.
pub const Civil.seconds_since_epoch := fn(civil: Civil) -> s64
requires civil.time.is_valid()
{
    let clock := civil.time;
    return civil.date.days() * SECONDS_PER_DAY + s64.(clock.hour) * 3600 + s64.(clock.minute) * 60 + clock.second;
};

const SUNDAY_REGIONS := "AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN JM JP KE KH KR LA MH MM MO MT MX MZ NI NP PA PE PH PK PR PT PY SA SG SV TH TT TW UM US VE VI WS YE ZA ZW";
const SATURDAY_REGIONS := "AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY";
const FRIDAY_REGIONS := "MV";

/// The region a language is most spoken in, for a locale that names none.
const REGIONS_LIKELY := "am-ET ar-EG bn-BD en-US fa-IR he-IL hi-IN id-ID ja-JP ko-KR pt-BR th-TH ur-PK zh-CN";

/// The day a week starts with where `locale` is used, a tag as `en-US`, `zh-Hant-TW` or `pt_BR`, from CLDR. Monday for
/// every other.
pub const first_weekday := fn(locale: String) -> Weekday {
    let bytes := locale.bytes();
    let mut region_bytes: u8[2] = .{};
    let mut language_count := bytes.count;
    let mut start: u64 = 0;
    for at in 0 ..= bytes.count {
        if at < bytes.count and bytes[at] != '-' and bytes[at] != '_' {
            continue;
        }
        if start == 0 {
            language_count = at;
        } else if at - start == 2 and text.is_letter(bytes[start]) and text.is_letter(bytes[start + 1]) {
            region_bytes = .{ text.to_ascii_upper(bytes[start]), text.to_ascii_upper(bytes[start + 1]) };
            break;
        }
        start = at + 1;
    }
    if region_bytes[0] == 0 {
        for likely in text.fields(REGIONS_LIKELY) {
            let pair := likely.bytes();
            if text.equal_ignore_ascii_case(pair[..2], bytes[..language_count]) {
                region_bytes = .{ pair[3], pair[4] };
            }
        }
    }
    if region_bytes[0] == 0 {
        return .monday;
    }
    return if text.contains(SUNDAY_REGIONS.bytes(), region_bytes[..]) {
        .sunday
    } else if text.contains(SATURDAY_REGIONS.bytes(), region_bytes[..]) {
        .saturday
    } else if text.contains(FRIDAY_REGIONS.bytes(), region_bytes[..]) {
        .friday
    } else {
        .monday
    };
};

// Text forms.

const DAY_NAMES := "MonTueWedThuFriSatSun";
const MONTH_NAMES := "JanFebMarAprMayJunJulAugSepOctNovDec";

const name_of := fn(names: String, index: u64) -> String {
    return names[index * 3 .. index * 3 + 3];
};

/// `2026-09-20`.
pub const Date.format := fn(date: *Date, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    out.write(f"{date.year:0>4}-{date.month:0>2}-{date.day:0>2}")!;
};

pub const Date.parse := fn(source: String) -> Result(Date, ParseError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    let date := cursor.date()!;
    cursor.finish()!;
    return date;
};

/// `14:03:11`, with a fraction where there is one.
pub const TimeOfDay.format := fn(
    moment: *TimeOfDay,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(f"{moment.hour:0>2}:{moment.minute:0>2}:")!;
    if moment.second < 10 {
        out.write("0")!;
    }
    fraction_write(out, moment.second, moment.nanosecond, 9)!;
};

/// Reads `14:03:11.5`.
pub const TimeOfDay.parse := fn(source: String) -> Result(TimeOfDay, ParseError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    let clock := cursor.clock(.fraction)!;
    cursor.finish()!;
    return clock;
};

/// RFC 3339 in UTC, `2026-09-20T14:03:11.25Z`, with as many digits as are exact.
pub const Instant.format := fn(
    instant: *Instant,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    let civil := instant.utc();
    out.write(f"{civil.date}T{civil.time}Z")!;
};

/// `2026-09-20 14:03:11 UTC`, for a person.
pub const Instant.readable := fn(instant: Instant) -> String {
    let civil := instant.utc();
    return f"{civil.date} {civil.time.to_second()} UTC";
};

/// `2026-09-20-140311`, which every file system takes and which sorts by time.
pub const Instant.file_name := fn(instant: Instant) -> String {
    let civil := instant.utc();
    return f"{civil.date}-{civil.time.hour:0>2}{civil.time.minute:0>2}{civil.time.second:0>2}";
};

/// Without its fraction.
pub const TimeOfDay.to_second := fn(moment: TimeOfDay) -> TimeOfDay {
    return .{ hour = moment.hour, minute = moment.minute, second = moment.second };
};

/// RFC 9110's date, `Sun, 06 Nov 1994 08:49:37 GMT`, as every HTTP date header takes it. A fraction is dropped.
pub const Instant.http_date := fn(instant: Instant) -> String {
    let civil := instant.utc();
    let date := civil.date;
    let day_name := name_of(DAY_NAMES, meta.enum_value(date.weekday()));
    let month_name := name_of(MONTH_NAMES, date.month - 1);
    return f"{day_name}, {date.day:0>2} {month_name} {date.year:0>4} {civil.time.to_second()} GMT";
};

/// Reads RFC 3339 strictly: `T` and `Z` in either case, an offset as `+02:00`, up to nine digits of a second.
pub const Instant.parse := fn(source: String) -> Result(Instant, ParseError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    let date := cursor.date()!;
    if not cursor.take('T') {
        cursor.expect('t')!;
    }
    let clock := cursor.clock(.fraction)!;
    let offset_seconds := cursor.offset()!;
    cursor.finish()!;
    let .some(instant) := Civil.{ date, time = clock }.at_offset(offset_seconds) else {
        return .error(.out_of_range(0));
    };
    return instant;
};

/// Reads the one form `http_date` writes. The weekday has to be the date's.
pub const http_date_parse := fn(source: String) -> Result(Instant, ParseError) {
    let mut cursor: Cursor = .{ bytes = source.bytes() };
    let .some(weekday) := cursor.name(DAY_NAMES) else {
        return .error(cursor.missing(.day_name(0)));
    };
    if not cursor.take(',') {
        return .error(cursor.missing(.obsolete_format(0)));
    }
    cursor.expect(' ')!;
    let day_start := cursor.at;
    let day := cursor.digits(2)!;
    cursor.expect(' ')!;
    let month_start := cursor.at;
    let .some(month) := cursor.name(MONTH_NAMES) else {
        return .error(cursor.missing(.month_name(month_start)));
    };
    cursor.expect(' ')!;
    let year := cursor.digits(4)!;
    let .some(date) := Date.checked(convert.exact(s32, year), month + 1, convert.exact(u8, day)) else {
        return .error(.day_range(day_start));
    };
    if meta.enum_value(date.weekday()) != weekday {
        return .error(.weekday_mismatch(0));
    }
    cursor.expect(' ')!;
    let clock := cursor.clock(.whole)!;
    cursor.expect(' ')!;
    let zone_start := cursor.at;
    if not cursor.take('G') or not cursor.take('M') or not cursor.take('T') {
        return .error(cursor.missing(.expected_gmt(zone_start)));
    }
    cursor.finish()!;
    let .some(instant) := Civil.{ date, time = clock }.utc() else {
        return .error(.out_of_range(0));
    };
    return instant;
};

const Cursor := struct {
    bytes: Slice(*u8);
    at: u64 = 0;
};

/// `found`, or `truncated` where the text simply ended.
const Cursor.missing := fn(cursor: *Cursor, found: ParseError) -> ParseError {
    return if cursor.at >= cursor.bytes.count { .truncated(cursor.bytes.count) } else { found };
};

const Cursor.take := fn(cursor: *mut Cursor, wanted: u8) -> b8 {
    if cursor.at < cursor.bytes.count and cursor.bytes[cursor.at] == wanted {
        cursor.at += 1;
        return true;
    }
    return false;
};

const Cursor.expect := fn(cursor: *mut Cursor, wanted: u8) -> Result(void, ParseError) {
    if not cursor.take(wanted) {
        return .error(cursor.missing(.expected_separator(cursor.at)));
    }
};

const Cursor.finish := fn(cursor: *Cursor) -> Result(void, ParseError) {
    if cursor.at < cursor.bytes.count {
        return .error(.trailing_bytes(cursor.at));
    }
};

const Cursor.digit := fn(cursor: *mut Cursor) -> ?u8 {
    if cursor.at < cursor.bytes.count and text.is_digit(cursor.bytes[cursor.at]) {
        cursor.at += 1;
        return .some(cursor.bytes[cursor.at - 1] - '0');
    }
    return .none;
};

/// Exactly `count` of them.
const Cursor.digits := fn(cursor: *mut Cursor, count: u64) -> Result(u32, ParseError) {
    let mut value: u32 = 0;
    for _ in 0 .. count {
        let .some(digit) := cursor.digit() else {
            return .error(cursor.missing(.expected_digit(cursor.at)));
        };
        value = value * 10 + digit;
    }
    return value;
};

/// One to `count_max` of them.
const Cursor.number := fn(cursor: *mut Cursor, count_max: u64) -> Result(u64, ParseError) {
    let start := cursor.at;
    let mut value: u64 = 0;
    while let .some(digit) := cursor.digit() limit none {
        if cursor.at - start > count_max {
            return .error(.out_of_range(start));
        }
        value = value * 10 + digit;
    }
    if cursor.at == start {
        return .error(cursor.missing(.expected_digit(start)));
    }
    return value;
};

/// Which of `names`, three letters each, stands here.
const Cursor.name := fn(cursor: *mut Cursor, names: String) -> ?u8 {
    let rest := cursor.bytes[cursor.at..];
    if rest.count < 3 {
        return .none;
    }
    for index in 0 .. names.count / 3 {
        if name_of(names, index).bytes() == rest[..3] {
            cursor.at += 3;
            return .some(convert.exact(u8, index));
        }
    }
    return .none;
};

const Cursor.unit := fn(cursor: *mut Cursor) -> ?s64 {
    if cursor.take('h') {
        return .some(PER_HOUR);
    }
    if cursor.take('s') {
        return .some(PER_SECOND);
    }
    if cursor.take('m') {
        return .some(if cursor.take('s') { PER_MILLISECOND } else { PER_MINUTE });
    }
    if cursor.take('u') and cursor.take('s') {
        return .some(PER_MICROSECOND);
    }
    return if cursor.take('n') and cursor.take('s') { .some(1) } else { .none };
};

const Cursor.date := fn(cursor: *mut Cursor) -> Result(Date, ParseError) {
    let year := cursor.digits(4)!;
    cursor.expect('-')!;
    let month_start := cursor.at;
    let month := cursor.digits(2)!;
    if month < 1 or month > 12 {
        return .error(.month_range(month_start));
    }
    cursor.expect('-')!;
    let day_start := cursor.at;
    let day := cursor.digits(2)!;
    let .some(date) := Date.checked(convert.exact(s32, year), convert.exact(u8, month), convert.exact(u8, day)) else {
        return .error(.day_range(day_start));
    };
    return date;
};

const Precision := enum {
    whole;
    fraction;
};

const Cursor.clock := fn(cursor: *mut Cursor, precision: Precision) -> Result(TimeOfDay, ParseError) {
    let hour_start := cursor.at;
    let hour := cursor.digits(2)!;
    if hour > 23 {
        return .error(.hour_range(hour_start));
    }
    cursor.expect(':')!;
    let minute_start := cursor.at;
    let minute := cursor.digits(2)!;
    if minute > 59 {
        return .error(.minute_range(minute_start));
    }
    cursor.expect(':')!;
    let second_start := cursor.at;
    let second := cursor.digits(2)!;
    if second == 60 {
        return .error(.leap_second(second_start));
    }
    if second > 60 {
        return .error(.second_range(second_start));
    }
    return TimeOfDay.{
        hour = convert.exact(u8, hour),
        minute = convert.exact(u8, minute),
        second = convert.exact(u8, second),
        nanosecond = if precision == .fraction and cursor.take('.') { cursor.fraction()! } else { 0 },
    };
};

/// The digits after the point as nanoseconds.
const Cursor.fraction := fn(cursor: *mut Cursor) -> Result(u32, ParseError) {
    let start := cursor.at;
    let mut value: u32 = 0;
    while let .some(digit) := cursor.digit() limit none {
        if cursor.at - start > 9 {
            return .error(.fraction_too_long(start));
        }
        value = value * 10 + digit;
    }
    if cursor.at == start {
        return .error(cursor.missing(.expected_digit(start)));
    }
    for _ in cursor.at - start .. 9 {
        value *= 10;
    }
    return value;
};

/// Seconds ahead of UTC.
const Cursor.offset := fn(cursor: *mut Cursor) -> Result(s32, ParseError) {
    let start := cursor.at;
    if cursor.take('Z') or cursor.take('z') {
        return 0;
    }
    let is_behind := cursor.take('-');
    if not is_behind and not cursor.take('+') {
        return .error(cursor.missing(.expected_offset(start)));
    }
    let hour := cursor.digits(2)!;
    cursor.expect(':')!;
    let minute := cursor.digits(2)!;
    if hour > 23 or minute > 59 {
        return .error(.offset_range(start));
    }
    let ahead := convert.exact(s32, hour * 3600 + minute * 60);
    return if is_behind { -ahead } else { ahead };
};
