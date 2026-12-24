//! HTTP: requests, answers and what a handler is given, read strictly and written safely.
//!
//! - `Exchange` is one request with its answer, `Request`, `Response` and `Problem` its parts.
//! - `RequestParser` is the one way in from the wire, `Response.head` the one way out.
//! - `Cookie`, `Multipart`, `Network` and `RequestId` are what the headers hold.
//!
//! The server is a table of functions and what runs it, each part with its own file to read:
//!
//! - `std/http/route`: `Route` tags a function as the answer to a method and a path, and the requirements above it run
//!   before it, in their order. `std/http/router`: the table, made while compiling. `std/http/server`: `serve`.
//! - `std/http/guard`, `std/http/idempotency`, `std/http/webhook` and `std/http/cross_origin`: `Throttle`, `SignedLink`,
//!   `Once`, `Webhook` and `CrossOrigin`, the requirements and policies that come with it. `std/http/share`: how clients
//!   share what a server has few of.
//! - `std/http/static`, `std/http/openapi`, `std/http/sockets` and `std/http/livereload`: files, the document,
//!   websockets, and a page that reloads itself.
//!
//! The client is its own scope, `std/http/client`, so that a server which calls nobody links no curl and is granted
//! none.
//!
//! What holds a credential is `SecretText` or `CookieValue`, which nothing prints: a header is one by its name, whoever
//! adds it. `reveal` is the word to search for in a review.
scope http;

const cookie := scope "std/http/cookie";
const cross_origin := scope "std/http/cross_origin";
const exchange := scope "std/http/exchange";
const guard := scope "std/http/guard";
const headers := scope "std/http/headers";
const idempotency := scope "std/http/idempotency";
const livereload := scope "std/http/livereload";
const message := scope "std/http/message";
const multipart := scope "std/http/multipart";
const network := scope "std/http/network";
const openapi_document := scope "std/http/openapi";
const request := scope "std/http/request";
const response := scope "std/http/response";
const route := scope "std/http/route";
const router_table := scope "std/http/router";
const server := scope "std/http/server";
const sockets := scope "std/http/sockets";
const static_files := scope "std/http/static";
const webhook := scope "std/http/webhook";
const websocket := scope "std/http/websocket";
const wire := scope "std/http/wire";

pub const Method := message.Method;
pub const Status := message.Status;
pub const MediaType := message.MediaType;
pub const Encoding := message.Encoding;
pub const RequestId := message.RequestId;
pub const SecretText := message.SecretText;
pub const Problem := message.Problem;
pub const ProblemField := message.ProblemField;

pub const HEADERS_MAX := headers.HEADERS_MAX;
pub const Header := headers.Header;
pub const HeaderValue := headers.HeaderValue;
pub const HeaderError := headers.HeaderError;
pub const Headers := headers.Headers;

pub const Version := request.Version;
pub const Request := request.Request;
pub const RequestLimits := request.RequestLimits;
pub const RequestParser := request.RequestParser;
pub const ParsedRequest := request.ParsedRequest;
pub const CONTINUE := request.CONTINUE;
pub const ParseError := wire.ParseError;
pub const Refusal := wire.Refusal;
pub const Rule := wire.Rule;
pub const FORM_FIELDS_MAX := request.FORM_FIELDS_MAX;
pub const FormField := request.FormField;
pub const FormError := request.FormError;
pub const BodyError := request.BodyError;
pub const pairs_read := request.pairs_read;
pub const ByteRange := request.ByteRange;
pub const RangeAnswer := request.RangeAnswer;
pub const range_parse := request.range_parse;

pub const Response := response.Response;
pub const ResponseError := response.ResponseError;
pub const HeadOptions := response.HeadOptions;
pub const SecurityHeaders := response.SecurityHeaders;

pub const Cookie := cookie.Cookie;
pub const CookieValue := cookie.CookieValue;
pub const CookieError := cookie.CookieError;
pub const CookiePair := cookie.CookiePair;
pub const SameSite := cookie.SameSite;
pub const cookie_value := cookie.cookie_value;
pub const cookies_parse := cookie.parse;

pub const Multipart := multipart.Multipart;
pub const MultipartError := multipart.MultipartError;
pub const Part := multipart.Part;

pub const Network := network.Network;
pub const NetworkError := network.NetworkError;
pub const is_public := network.is_public;
pub const host_network := network.host_network;

pub const Exchange := exchange.Exchange;
pub const ExchangeOptions := exchange.ExchangeOptions;
pub const Refused := exchange.Refused;
pub const path_is_local := exchange.path_is_local;

pub const Route := route.Route;
pub const Passive := route.Passive;
pub const Requirement := route.Requirement;
pub const Credential := route.Credential;
pub const Body := route.Body;
pub const Met := route.Met;
pub const RefuseOptions := route.RefuseOptions;
pub const refuse := route.refuse;
pub const identify := route.identify;
pub const path_part := route.path_part;
pub const path_names := route.path_names;
pub const CrossOrigin := cross_origin.CrossOrigin;

pub const Router := router_table.Router;
pub const RouterOptions := router_table.RouterOptions;
pub const router := router_table.router;
pub const routers := router_table.routers;

pub const Services := guard.Services;
pub const Anyone := guard.Anyone;
pub const Unguarded := guard.Unguarded;
pub const Throttle := guard.Throttle;
pub const Throttler := guard.Throttler;
pub const SignedLink := guard.SignedLink;
pub const link_sign := guard.link_sign;
pub const link_verify := guard.link_verify;
pub const Maintenance := guard.Maintenance;
pub const maintenance_secret := guard.maintenance_secret;
pub const Once := idempotency.Once;
pub const OnceStore := idempotency.Store;
pub const Webhook := webhook.Webhook;
pub const Sender := webhook.Sender;
pub const Delivery := webhook.Delivery;
pub const DeliveryStore := webhook.DeliveryStore;

pub const Static := static_files.Static;
pub const StaticFile := static_files.StaticFile;
pub const StaticOptions := static_files.StaticOptions;
pub const PAGE_POLICY := static_files.PAGE_POLICY;
pub const PAGE_POLICY_FORMS := static_files.PAGE_POLICY_FORMS;
pub const static := static_files.static;
pub const OpenApiOptions := openapi_document.OpenApiOptions;
pub const openapi := openapi_document.openapi;
pub const live_reload := livereload.live_reload;

pub const DisconnectReason := sockets.DisconnectReason;
pub const Hub := sockets.Hub;
pub const SessionWatch := sockets.SessionWatch;
pub const HubOptions := sockets.HubOptions;
pub const Listener := sockets.Listener;
pub const Socket := sockets.Socket;
pub const UpgradeOptions := sockets.UpgradeOptions;
pub const UPGRADE_STATUSES := sockets.UPGRADE_STATUSES;
pub const STREAM_SCRIPT := sockets.STREAM_SCRIPT;
pub const upgrade := sockets.upgrade;
pub const Message := websocket.Message;
pub const CloseCode := websocket.CloseCode;

pub const Server := server.Server;
pub const ServerOptions := server.ServerOptions;
pub const Internal := server.Internal;
pub const StillRunning := server.StillRunning;
pub const Times := server.Times;
pub const serve := server.serve;
