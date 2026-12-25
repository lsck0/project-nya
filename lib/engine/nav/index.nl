//! Finding ways and following them: grids with a cost a cell, paths and flows over them, what a cell sees, the ground
//! of a 3D world, steering and avoidance, and errands to the named places of a map.
//!
//! Nothing here draws or reads a clock into an outcome: the same grid and the same questions give the same answers on
//! every machine. Budgets count cells.
scope nav;

pub const .{
    BLOCKED,
    COST_DEFAULT,
    Cell,
    Closest,
    Flow,
    Grid,
    Method,
    Options,
    Path,
    Refusal,
    STEP_DIAGONAL,
    STEP_STRAIGHT,
    Search,
    cell_at,
} := scope "engine/nav/grid";
pub const .{
    Floor,
    Ground,
    GroundOptions,
    ReadOptions,
    ReadReport,
    Route,
    RouteRefusal,
    Surface,
} := scope "engine/nav/ground";
pub const .{
    Errand,
    ErrandError,
    ErrandGoal,
    ErrandRoute,
    ErrandState,
    Lane,
    Place,
    Places,
    PlacesFault,
    ROUTE_CORNERS_MAX,
} := scope "engine/nav/place";
pub const .{ Answer, Answers, Question, Router, RouterOptions, Ticket } := scope "engine/nav/router";
pub const .{ Sight, hidden_by } := scope "engine/nav/sight";
pub const .{
    AvoidError,
    AvoidOptions,
    Avoidance,
    Body,
    NEIGHBOURS_MAX,
    Nearest,
    Steering,
    WALLS_MAX,
    Wall,
    WallIndex,
    Wander,
    Want,
    arrive,
    avoid,
    combine,
    flee,
    follow,
    integrate,
    seek,
    separate,
    walls_from_grid,
    walls_from_polygon,
    walls_from_rectangle,
    walls_nearest,
} := scope "engine/nav/steer";
