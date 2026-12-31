//! Written by `nya bind raylib.h`, never by hand, for x86_64-linux, aarch64-linux, riscv64-linux, x86_64-none,
//! aarch64-none, riscv64-none, aarch64-android, x86_64-android, riscv64-android, x86_64-windows, aarch64-windows,
//! wasm64-web.
scope raylib;

pub const RAYLIB_VERSION_MAJOR: c_int = 6;
pub const RAYLIB_VERSION_MINOR: c_int = 2;
pub const RAYLIB_VERSION_PATCH: c_int = 0;
pub const RAYLIB_VERSION: *u8 = "6.2";
pub const PI: c_float = 3.1415927;
pub const DEG2RAD: c_float = 0.017453292;
pub const RAD2DEG: c_float = 57.295776;

@c_layout
pub const Vector2 := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
};

@c_layout
pub const Vector3 := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
    z: c_float = 0.0;
};

@c_layout
pub const Vector4 := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
    z: c_float = 0.0;
    w: c_float = 0.0;
};

pub const Quaternion := Vector4;

@c_layout
pub const Matrix := struct {
    m0: c_float = 0.0;
    m4: c_float = 0.0;
    m8: c_float = 0.0;
    m12: c_float = 0.0;
    m1: c_float = 0.0;
    m5: c_float = 0.0;
    m9: c_float = 0.0;
    m13: c_float = 0.0;
    m2: c_float = 0.0;
    m6: c_float = 0.0;
    m10: c_float = 0.0;
    m14: c_float = 0.0;
    m3: c_float = 0.0;
    m7: c_float = 0.0;
    m11: c_float = 0.0;
    m15: c_float = 0.0;
};

@c_layout
pub const Color := struct {
    r: c_uchar = 0;
    g: c_uchar = 0;
    b: c_uchar = 0;
    a: c_uchar = 0;
};

@c_layout
pub const Rectangle := struct {
    x: c_float = 0.0;
    y: c_float = 0.0;
    width: c_float = 0.0;
    height: c_float = 0.0;
};

@c_layout
pub const Image := struct {
    data: ?*mut u8 = .none;
    width: c_int = 0;
    height: c_int = 0;
    mipmaps: c_int = 0;
    format: c_int = 0;
};

@c_layout
pub const Texture := struct {
    id: c_uint = 0;
    width: c_int = 0;
    height: c_int = 0;
    mipmaps: c_int = 0;
    format: c_int = 0;
};

pub const Texture2D := Texture;
pub const TextureCubemap := Texture;

@c_layout
pub const RenderTexture := struct {
    id: c_uint = 0;
    texture: Texture = .{};
    depth: Texture = .{};
};

pub const RenderTexture2D := RenderTexture;

@c_layout
pub const NPatchInfo := struct {
    source: Rectangle = .{};
    left: c_int = 0;
    top: c_int = 0;
    right: c_int = 0;
    bottom: c_int = 0;
    layout: c_int = 0;
};

@c_layout
pub const GlyphInfo := struct {
    value: c_int = 0;
    offsetX: c_int = 0;
    offsetY: c_int = 0;
    advanceX: c_int = 0;
    image: Image = .{};
};

@c_layout
pub const Font := struct {
    baseSize: c_int = 0;
    glyphCount: c_int = 0;
    glyphPadding: c_int = 0;
    texture: Texture2D = .{};
    recs: ?*mut Rectangle = .none;
    glyphs: ?*mut GlyphInfo = .none;
};

@c_layout
pub const Camera3D := struct {
    position: Vector3 = .{};
    target: Vector3 = .{};
    up: Vector3 = .{};
    fovy: c_float = 0.0;
    projection: c_int = 0;
};

pub const Camera := Camera3D;

@c_layout
pub const Camera2D := struct {
    offset: Vector2 = .{};
    target: Vector2 = .{};
    rotation: c_float = 0.0;
    zoom: c_float = 0.0;
};

@c_layout
pub const Mesh := struct {
    vertexCount: c_int = 0;
    triangleCount: c_int = 0;
    vertices: ?*mut c_float = .none;
    texcoords: ?*mut c_float = .none;
    texcoords2: ?*mut c_float = .none;
    normals: ?*mut c_float = .none;
    tangents: ?*mut c_float = .none;
    colors: ?*mut u8 = .none;
    indices: ?*mut c_ushort = .none;
    boneCount: c_int = 0;
    boneIndices: ?*mut u8 = .none;
    boneWeights: ?*mut c_float = .none;
    animVertices: ?*mut c_float = .none;
    animNormals: ?*mut c_float = .none;
    vaoId: c_uint = 0;
    vboId: ?*mut c_uint = .none;
};

@c_layout
pub const Shader := struct {
    id: c_uint = 0;
    locs: ?*mut c_int = .none;
};

@c_layout
pub const MaterialMap := struct {
    texture: Texture2D = .{};
    color: Color = .{};
    value: c_float = 0.0;
};

@c_layout
pub const Material := struct {
    shader: Shader = .{};
    maps: ?*mut MaterialMap = .none;
    params: c_float[4] = .{};
};

@c_layout
pub const Transform := struct {
    translation: Vector3 = .{};
    rotation: Quaternion = .{};
    scale: Vector3 = .{};
};

pub const ModelAnimPose := ?*mut Transform;

@c_layout
pub const BoneInfo := struct {
    name: u8[32] = .{};
    parent: c_int = 0;
};

@c_layout
pub const ModelSkeleton := struct {
    boneCount: c_uint = 0;
    bones: ?*mut BoneInfo = .none;
    bindPose: ModelAnimPose = .none;
};

@c_layout
pub const Model := struct {
    transform: Matrix = .{};
    meshCount: c_int = 0;
    materialCount: c_int = 0;
    meshes: ?*mut Mesh = .none;
    materials: ?*mut Material = .none;
    meshMaterial: ?*mut c_int = .none;
    skeleton: ModelSkeleton = .{};
    currentPose: ModelAnimPose = .none;
    boneMatrices: ?*mut Matrix = .none;
};

@c_layout
pub const ModelAnimation := struct {
    name: u8[32] = .{};
    boneCount: c_uint = 0;
    keyframeCount: c_int = 0;
    keyframePoses: ?*mut ModelAnimPose = .none;
};

@c_layout
pub const Ray := struct {
    position: Vector3 = .{};
    direction: Vector3 = .{};
};

@c_layout
pub const RayCollision := struct {
    hit: b8 = false;
    distance: c_float = 0.0;
    point: Vector3 = .{};
    normal: Vector3 = .{};
};

@c_layout
pub const BoundingBox := struct {
    min: Vector3 = .{};
    max: Vector3 = .{};
};

@c_layout
pub const Wave := struct {
    frameCount: c_uint = 0;
    sampleRate: c_uint = 0;
    sampleSize: c_uint = 0;
    channels: c_uint = 0;
    data: ?*mut u8 = .none;
};

@opaque
pub const rAudioBuffer := struct {};

@opaque
pub const rAudioProcessor := struct {};

@c_layout
pub const AudioStream := struct {
    buffer: ?*mut rAudioBuffer = .none;
    processor: ?*mut rAudioProcessor = .none;
    sampleRate: c_uint = 0;
    sampleSize: c_uint = 0;
    channels: c_uint = 0;
};

@c_layout
pub const Sound := struct {
    stream: AudioStream = .{};
    frameCount: c_uint = 0;
};

@c_layout
pub const Music := struct {
    stream: AudioStream = .{};
    frameCount: c_uint = 0;
    looping: b8 = false;
    ctxType: c_int = 0;
    ctxData: ?*mut u8 = .none;
};

@c_layout
pub const VrDeviceInfo := struct {
    hResolution: c_int = 0;
    vResolution: c_int = 0;
    hScreenSize: c_float = 0.0;
    vScreenSize: c_float = 0.0;
    eyeToScreenDistance: c_float = 0.0;
    lensSeparationDistance: c_float = 0.0;
    interpupillaryDistance: c_float = 0.0;
    lensDistortionValues: c_float[4] = .{};
    chromaAbCorrection: c_float[4] = .{};
};

@c_layout
pub const VrStereoConfig := struct {
    projection: Matrix[2] = .{};
    viewOffset: Matrix[2] = .{};
    leftLensCenter: c_float[2] = .{};
    rightLensCenter: c_float[2] = .{};
    leftScreenCenter: c_float[2] = .{};
    rightScreenCenter: c_float[2] = .{};
    scale: c_float[2] = .{};
    scaleIn: c_float[2] = .{};
};

@c_layout
pub const FilePathList := struct {
    count: c_uint = 0;
    paths: ?*mut ?*mut u8 = .none;
};

@c_layout
pub const AutomationEvent := struct {
    frame: c_uint = 0;
    type: c_uint = 0;
    params: c_int[4] = .{};
};

@c_layout
pub const AutomationEventList := struct {
    capacity: c_uint = 0;
    count: c_uint = 0;
    events: ?*mut AutomationEvent = .none;
};

pub const ConfigFlags := enum open u32 {
    FLAG_VSYNC_HINT = 64;
    FLAG_FULLSCREEN_MODE = 2;
    FLAG_WINDOW_RESIZABLE = 4;
    FLAG_WINDOW_UNDECORATED = 8;
    FLAG_WINDOW_HIDDEN = 128;
    FLAG_WINDOW_MINIMIZED = 512;
    FLAG_WINDOW_MAXIMIZED = 1024;
    FLAG_WINDOW_UNFOCUSED = 2048;
    FLAG_WINDOW_TOPMOST = 4096;
    FLAG_WINDOW_ALWAYS_RUN = 256;
    FLAG_WINDOW_TRANSPARENT = 16;
    FLAG_WINDOW_HIGHDPI = 8192;
    FLAG_WINDOW_MOUSE_PASSTHROUGH = 16384;
    FLAG_BORDERLESS_WINDOWED_MODE = 32768;
    FLAG_MSAA_4X_HINT = 32;
    FLAG_INTERLACED_HINT = 65536;
};

pub const TraceLogLevel := enum open u32 {
    LOG_ALL = 0;
    LOG_TRACE = 1;
    LOG_DEBUG = 2;
    LOG_INFO = 3;
    LOG_WARNING = 4;
    LOG_ERROR = 5;
    LOG_FATAL = 6;
    LOG_NONE = 7;
};

pub const KeyboardKey := enum open u32 {
    KEY_NULL = 0;
    KEY_APOSTROPHE = 39;
    KEY_COMMA = 44;
    KEY_MINUS = 45;
    KEY_PERIOD = 46;
    KEY_SLASH = 47;
    KEY_ZERO = 48;
    KEY_ONE = 49;
    KEY_TWO = 50;
    KEY_THREE = 51;
    KEY_FOUR = 52;
    KEY_FIVE = 53;
    KEY_SIX = 54;
    KEY_SEVEN = 55;
    KEY_EIGHT = 56;
    KEY_NINE = 57;
    KEY_SEMICOLON = 59;
    KEY_EQUAL = 61;
    KEY_A = 65;
    KEY_B = 66;
    KEY_C = 67;
    KEY_D = 68;
    KEY_E = 69;
    KEY_F = 70;
    KEY_G = 71;
    KEY_H = 72;
    KEY_I = 73;
    KEY_J = 74;
    KEY_K = 75;
    KEY_L = 76;
    KEY_M = 77;
    KEY_N = 78;
    KEY_O = 79;
    KEY_P = 80;
    KEY_Q = 81;
    KEY_R = 82;
    KEY_S = 83;
    KEY_T = 84;
    KEY_U = 85;
    KEY_V = 86;
    KEY_W = 87;
    KEY_X = 88;
    KEY_Y = 89;
    KEY_Z = 90;
    KEY_LEFT_BRACKET = 91;
    KEY_BACKSLASH = 92;
    KEY_RIGHT_BRACKET = 93;
    KEY_GRAVE = 96;
    KEY_SPACE = 32;
    KEY_ESCAPE = 256;
    KEY_ENTER = 257;
    KEY_TAB = 258;
    KEY_BACKSPACE = 259;
    KEY_INSERT = 260;
    KEY_DELETE = 261;
    KEY_RIGHT = 262;
    KEY_LEFT = 263;
    KEY_DOWN = 264;
    KEY_UP = 265;
    KEY_PAGE_UP = 266;
    KEY_PAGE_DOWN = 267;
    KEY_HOME = 268;
    KEY_END = 269;
    KEY_CAPS_LOCK = 280;
    KEY_SCROLL_LOCK = 281;
    KEY_NUM_LOCK = 282;
    KEY_PRINT_SCREEN = 283;
    KEY_PAUSE = 284;
    KEY_F1 = 290;
    KEY_F2 = 291;
    KEY_F3 = 292;
    KEY_F4 = 293;
    KEY_F5 = 294;
    KEY_F6 = 295;
    KEY_F7 = 296;
    KEY_F8 = 297;
    KEY_F9 = 298;
    KEY_F10 = 299;
    KEY_F11 = 300;
    KEY_F12 = 301;
    KEY_LEFT_SHIFT = 340;
    KEY_LEFT_CONTROL = 341;
    KEY_LEFT_ALT = 342;
    KEY_LEFT_SUPER = 343;
    KEY_RIGHT_SHIFT = 344;
    KEY_RIGHT_CONTROL = 345;
    KEY_RIGHT_ALT = 346;
    KEY_RIGHT_SUPER = 347;
    KEY_KB_MENU = 348;
    KEY_KP_0 = 320;
    KEY_KP_1 = 321;
    KEY_KP_2 = 322;
    KEY_KP_3 = 323;
    KEY_KP_4 = 324;
    KEY_KP_5 = 325;
    KEY_KP_6 = 326;
    KEY_KP_7 = 327;
    KEY_KP_8 = 328;
    KEY_KP_9 = 329;
    KEY_KP_DECIMAL = 330;
    KEY_KP_DIVIDE = 331;
    KEY_KP_MULTIPLY = 332;
    KEY_KP_SUBTRACT = 333;
    KEY_KP_ADD = 334;
    KEY_KP_ENTER = 335;
    KEY_KP_EQUAL = 336;
    KEY_BACK = 4;
    KEY_MENU = 5;
    KEY_VOLUME_UP = 24;
    KEY_VOLUME_DOWN = 25;
};

pub const MOUSE_LEFT_BUTTON: c_int = 0;
pub const MOUSE_RIGHT_BUTTON: c_int = 1;
pub const MOUSE_MIDDLE_BUTTON: c_int = 2;

pub const MouseButton := enum open u32 {
    MOUSE_BUTTON_LEFT = 0;
    MOUSE_BUTTON_RIGHT = 1;
    MOUSE_BUTTON_MIDDLE = 2;
    MOUSE_BUTTON_SIDE = 3;
    MOUSE_BUTTON_EXTRA = 4;
    MOUSE_BUTTON_FORWARD = 5;
    MOUSE_BUTTON_BACK = 6;
};

pub const MouseCursor := enum open u32 {
    MOUSE_CURSOR_DEFAULT = 0;
    MOUSE_CURSOR_ARROW = 1;
    MOUSE_CURSOR_IBEAM = 2;
    MOUSE_CURSOR_CROSSHAIR = 3;
    MOUSE_CURSOR_POINTING_HAND = 4;
    MOUSE_CURSOR_RESIZE_EW = 5;
    MOUSE_CURSOR_RESIZE_NS = 6;
    MOUSE_CURSOR_RESIZE_NWSE = 7;
    MOUSE_CURSOR_RESIZE_NESW = 8;
    MOUSE_CURSOR_RESIZE_ALL = 9;
    MOUSE_CURSOR_NOT_ALLOWED = 10;
};

pub const GamepadButton := enum open u32 {
    GAMEPAD_BUTTON_UNKNOWN = 0;
    GAMEPAD_BUTTON_LEFT_FACE_UP = 1;
    GAMEPAD_BUTTON_LEFT_FACE_RIGHT = 2;
    GAMEPAD_BUTTON_LEFT_FACE_DOWN = 3;
    GAMEPAD_BUTTON_LEFT_FACE_LEFT = 4;
    GAMEPAD_BUTTON_RIGHT_FACE_UP = 5;
    GAMEPAD_BUTTON_RIGHT_FACE_RIGHT = 6;
    GAMEPAD_BUTTON_RIGHT_FACE_DOWN = 7;
    GAMEPAD_BUTTON_RIGHT_FACE_LEFT = 8;
    GAMEPAD_BUTTON_LEFT_TRIGGER_1 = 9;
    GAMEPAD_BUTTON_LEFT_TRIGGER_2 = 10;
    GAMEPAD_BUTTON_RIGHT_TRIGGER_1 = 11;
    GAMEPAD_BUTTON_RIGHT_TRIGGER_2 = 12;
    GAMEPAD_BUTTON_MIDDLE_LEFT = 13;
    GAMEPAD_BUTTON_MIDDLE = 14;
    GAMEPAD_BUTTON_MIDDLE_RIGHT = 15;
    GAMEPAD_BUTTON_LEFT_THUMB = 16;
    GAMEPAD_BUTTON_RIGHT_THUMB = 17;
};

pub const GamepadAxis := enum open u32 {
    GAMEPAD_AXIS_LEFT_X = 0;
    GAMEPAD_AXIS_LEFT_Y = 1;
    GAMEPAD_AXIS_RIGHT_X = 2;
    GAMEPAD_AXIS_RIGHT_Y = 3;
    GAMEPAD_AXIS_LEFT_TRIGGER = 4;
    GAMEPAD_AXIS_RIGHT_TRIGGER = 5;
};

pub const MaterialMapIndex := enum open u32 {
    MATERIAL_MAP_ALBEDO = 0;
    MATERIAL_MAP_METALNESS = 1;
    MATERIAL_MAP_NORMAL = 2;
    MATERIAL_MAP_ROUGHNESS = 3;
    MATERIAL_MAP_OCCLUSION = 4;
    MATERIAL_MAP_EMISSION = 5;
    MATERIAL_MAP_HEIGHT = 6;
    MATERIAL_MAP_CUBEMAP = 7;
    MATERIAL_MAP_IRRADIANCE = 8;
    MATERIAL_MAP_PREFILTER = 9;
    MATERIAL_MAP_BRDF = 10;
};

pub const MATERIAL_MAP_DIFFUSE: c_int = 0;
pub const MATERIAL_MAP_SPECULAR: c_int = 1;

pub const ShaderLocationIndex := enum open u32 {
    SHADER_LOC_VERTEX_POSITION = 0;
    SHADER_LOC_VERTEX_TEXCOORD01 = 1;
    SHADER_LOC_VERTEX_TEXCOORD02 = 2;
    SHADER_LOC_VERTEX_NORMAL = 3;
    SHADER_LOC_VERTEX_TANGENT = 4;
    SHADER_LOC_VERTEX_COLOR = 5;
    SHADER_LOC_MATRIX_MVP = 6;
    SHADER_LOC_MATRIX_VIEW = 7;
    SHADER_LOC_MATRIX_PROJECTION = 8;
    SHADER_LOC_MATRIX_MODEL = 9;
    SHADER_LOC_MATRIX_NORMAL = 10;
    SHADER_LOC_VECTOR_VIEW = 11;
    SHADER_LOC_COLOR_DIFFUSE = 12;
    SHADER_LOC_COLOR_SPECULAR = 13;
    SHADER_LOC_COLOR_AMBIENT = 14;
    SHADER_LOC_MAP_ALBEDO = 15;
    SHADER_LOC_MAP_METALNESS = 16;
    SHADER_LOC_MAP_NORMAL = 17;
    SHADER_LOC_MAP_ROUGHNESS = 18;
    SHADER_LOC_MAP_OCCLUSION = 19;
    SHADER_LOC_MAP_EMISSION = 20;
    SHADER_LOC_MAP_HEIGHT = 21;
    SHADER_LOC_MAP_CUBEMAP = 22;
    SHADER_LOC_MAP_IRRADIANCE = 23;
    SHADER_LOC_MAP_PREFILTER = 24;
    SHADER_LOC_MAP_BRDF = 25;
    SHADER_LOC_VERTEX_BONEIDS = 26;
    SHADER_LOC_VERTEX_BONEWEIGHTS = 27;
    SHADER_LOC_MATRIX_BONETRANSFORMS = 28;
    SHADER_LOC_VERTEX_INSTANCETRANSFORM = 29;
};

pub const SHADER_LOC_MAP_DIFFUSE: c_int = 15;
pub const SHADER_LOC_MAP_SPECULAR: c_int = 16;

pub const ShaderUniformDataType := enum open u32 {
    SHADER_UNIFORM_FLOAT = 0;
    SHADER_UNIFORM_VEC2 = 1;
    SHADER_UNIFORM_VEC3 = 2;
    SHADER_UNIFORM_VEC4 = 3;
    SHADER_UNIFORM_INT = 4;
    SHADER_UNIFORM_IVEC2 = 5;
    SHADER_UNIFORM_IVEC3 = 6;
    SHADER_UNIFORM_IVEC4 = 7;
    SHADER_UNIFORM_UINT = 8;
    SHADER_UNIFORM_UIVEC2 = 9;
    SHADER_UNIFORM_UIVEC3 = 10;
    SHADER_UNIFORM_UIVEC4 = 11;
    SHADER_UNIFORM_SAMPLER2D = 12;
};

pub const ShaderAttributeDataType := enum open u32 {
    SHADER_ATTRIB_FLOAT = 0;
    SHADER_ATTRIB_VEC2 = 1;
    SHADER_ATTRIB_VEC3 = 2;
    SHADER_ATTRIB_VEC4 = 3;
};

pub const PixelFormat := enum open u32 {
    PIXELFORMAT_UNCOMPRESSED_GRAYSCALE = 1;
    PIXELFORMAT_UNCOMPRESSED_GRAY_ALPHA = 2;
    PIXELFORMAT_UNCOMPRESSED_R5G6B5 = 3;
    PIXELFORMAT_UNCOMPRESSED_R8G8B8 = 4;
    PIXELFORMAT_UNCOMPRESSED_R5G5B5A1 = 5;
    PIXELFORMAT_UNCOMPRESSED_R4G4B4A4 = 6;
    PIXELFORMAT_UNCOMPRESSED_R8G8B8A8 = 7;
    PIXELFORMAT_UNCOMPRESSED_R32 = 8;
    PIXELFORMAT_UNCOMPRESSED_R32G32B32 = 9;
    PIXELFORMAT_UNCOMPRESSED_R32G32B32A32 = 10;
    PIXELFORMAT_UNCOMPRESSED_R16 = 11;
    PIXELFORMAT_UNCOMPRESSED_R16G16B16 = 12;
    PIXELFORMAT_UNCOMPRESSED_R16G16B16A16 = 13;
    PIXELFORMAT_COMPRESSED_DXT1_RGB = 14;
    PIXELFORMAT_COMPRESSED_DXT1_RGBA = 15;
    PIXELFORMAT_COMPRESSED_DXT3_RGBA = 16;
    PIXELFORMAT_COMPRESSED_DXT5_RGBA = 17;
    PIXELFORMAT_COMPRESSED_ETC1_RGB = 18;
    PIXELFORMAT_COMPRESSED_ETC2_RGB = 19;
    PIXELFORMAT_COMPRESSED_ETC2_EAC_RGBA = 20;
    PIXELFORMAT_COMPRESSED_PVRT_RGB = 21;
    PIXELFORMAT_COMPRESSED_PVRT_RGBA = 22;
    PIXELFORMAT_COMPRESSED_ASTC_4x4_RGBA = 23;
    PIXELFORMAT_COMPRESSED_ASTC_8x8_RGBA = 24;
};

pub const TextureFilter := enum open u32 {
    TEXTURE_FILTER_POINT = 0;
    TEXTURE_FILTER_BILINEAR = 1;
    TEXTURE_FILTER_TRILINEAR = 2;
    TEXTURE_FILTER_ANISOTROPIC_4X = 3;
    TEXTURE_FILTER_ANISOTROPIC_8X = 4;
    TEXTURE_FILTER_ANISOTROPIC_16X = 5;
};

pub const TextureWrap := enum open u32 {
    TEXTURE_WRAP_REPEAT = 0;
    TEXTURE_WRAP_CLAMP = 1;
    TEXTURE_WRAP_MIRROR_REPEAT = 2;
    TEXTURE_WRAP_MIRROR_CLAMP = 3;
};

pub const CubemapLayout := enum open u32 {
    CUBEMAP_LAYOUT_AUTO_DETECT = 0;
    CUBEMAP_LAYOUT_LINE_VERTICAL = 1;
    CUBEMAP_LAYOUT_LINE_HORIZONTAL = 2;
    CUBEMAP_LAYOUT_CROSS_THREE_BY_FOUR = 3;
    CUBEMAP_LAYOUT_CROSS_FOUR_BY_THREE = 4;
};

pub const FontType := enum open u32 {
    FONT_DEFAULT = 0;
    FONT_BITMAP = 1;
    FONT_SDF = 2;
};

pub const BlendMode := enum open u32 {
    BLEND_ALPHA = 0;
    BLEND_ADDITIVE = 1;
    BLEND_MULTIPLIED = 2;
    BLEND_ADD_COLORS = 3;
    BLEND_SUBTRACT_COLORS = 4;
    BLEND_ALPHA_PREMULTIPLY = 5;
    BLEND_CUSTOM = 6;
    BLEND_CUSTOM_SEPARATE = 7;
};

pub const Gesture := enum open u32 {
    GESTURE_NONE = 0;
    GESTURE_TAP = 1;
    GESTURE_DOUBLETAP = 2;
    GESTURE_HOLD = 4;
    GESTURE_DRAG = 8;
    GESTURE_SWIPE_RIGHT = 16;
    GESTURE_SWIPE_LEFT = 32;
    GESTURE_SWIPE_UP = 64;
    GESTURE_SWIPE_DOWN = 128;
    GESTURE_PINCH_IN = 256;
    GESTURE_PINCH_OUT = 512;
};

pub const CameraMode := enum open u32 {
    CAMERA_CUSTOM = 0;
    CAMERA_FREE = 1;
    CAMERA_ORBITAL = 2;
    CAMERA_FIRST_PERSON = 3;
    CAMERA_THIRD_PERSON = 4;
};

pub const CameraProjection := enum open u32 {
    CAMERA_PERSPECTIVE = 0;
    CAMERA_ORTHOGRAPHIC = 1;
};

pub const NPatchLayout := enum open u32 {
    NPATCH_NINE_PATCH = 0;
    NPATCH_THREE_PATCH_VERTICAL = 1;
    NPATCH_THREE_PATCH_HORIZONTAL = 2;
};

pub const LoadFileDataCallback := ?c_fn(fn(argument_0: ?*u8, argument_1: ?*mut c_int) -> ?*mut u8);
pub const SaveFileDataCallback := ?c_fn(fn(argument_0: ?*u8, argument_1: ?*u8, argument_2: c_int) -> b8);
pub const LoadFileTextCallback := ?c_fn(fn(argument_0: ?*u8) -> ?*mut u8);
pub const SaveFileTextCallback := ?c_fn(fn(argument_0: ?*u8, argument_1: ?*u8) -> b8);

@c_import(.{ library = "raylib" })
pub const InitWindow: fn(width: c_int, height: c_int, title: ?*u8);

@c_import(.{ library = "raylib" })
pub const CloseWindow: fn();

@c_import(.{ library = "raylib" })
pub const WindowShouldClose: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowReady: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowFullscreen: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowHidden: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowMinimized: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowMaximized: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowFocused: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowResized: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const IsWindowState: fn(flag: c_uint) -> b8;

@c_import(.{ library = "raylib" })
pub const SetWindowState: fn(flags: c_uint);

@c_import(.{ library = "raylib" })
pub const ClearWindowState: fn(flags: c_uint);

@c_import(.{ library = "raylib" })
pub const ToggleFullscreen: fn();

@c_import(.{ library = "raylib" })
pub const ToggleBorderlessWindowed: fn();

@c_import(.{ library = "raylib" })
pub const MaximizeWindow: fn();

@c_import(.{ library = "raylib" })
pub const MinimizeWindow: fn();

@c_import(.{ library = "raylib" })
pub const RestoreWindow: fn();

@c_import(.{ library = "raylib" })
pub const SetWindowIcon: fn(image: Image);

@c_import(.{ library = "raylib" })
pub const SetWindowIcons: fn(images: ?*mut Image, count: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowTitle: fn(title: ?*u8);

@c_import(.{ library = "raylib" })
pub const SetWindowPosition: fn(x: c_int, y: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowMonitor: fn(monitor: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowMinSize: fn(width: c_int, height: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowMaxSize: fn(width: c_int, height: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowSize: fn(width: c_int, height: c_int);

@c_import(.{ library = "raylib" })
pub const SetWindowOpacity: fn(opacity: c_float);

@c_import(.{ library = "raylib" })
pub const SetWindowFocused: fn();

@c_import(.{ library = "raylib" })
pub const GetWindowHandle: fn() -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const GetScreenWidth: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetScreenHeight: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetRenderWidth: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetRenderHeight: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorCount: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetCurrentMonitor: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorPosition: fn(monitor: c_int) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetMonitorWidth: fn(monitor: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorHeight: fn(monitor: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorPhysicalWidth: fn(monitor: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorPhysicalHeight: fn(monitor: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMonitorRefreshRate: fn(monitor: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetWindowPosition: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetWindowScaleDPI: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetMonitorName: fn(monitor: c_int) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const SetClipboardText: fn(text: ?*u8);

@c_import(.{ library = "raylib" })
pub const GetClipboardText: fn() -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetClipboardImage: fn() -> Image;

@c_import(.{ library = "raylib" })
pub const EnableEventWaiting: fn();

@c_import(.{ library = "raylib" })
pub const DisableEventWaiting: fn();

@c_import(.{ library = "raylib" })
pub const ShowCursor: fn();

@c_import(.{ library = "raylib" })
pub const HideCursor: fn();

@c_import(.{ library = "raylib" })
pub const IsCursorHidden: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const EnableCursor: fn();

@c_import(.{ library = "raylib" })
pub const DisableCursor: fn();

@c_import(.{ library = "raylib" })
pub const IsCursorOnScreen: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const ClearBackground: fn(color: Color);

@c_import(.{ library = "raylib" })
pub const BeginDrawing: fn();

@c_import(.{ library = "raylib" })
pub const EndDrawing: fn();

@c_import(.{ library = "raylib" })
pub const BeginMode2D: fn(camera: Camera2D);

@c_import(.{ library = "raylib" })
pub const EndMode2D: fn();

@c_import(.{ library = "raylib" })
pub const BeginMode3D: fn(camera: Camera3D);

@c_import(.{ library = "raylib" })
pub const EndMode3D: fn();

@c_import(.{ library = "raylib" })
pub const BeginTextureMode: fn(target: RenderTexture2D);

@c_import(.{ library = "raylib" })
pub const EndTextureMode: fn();

@c_import(.{ library = "raylib" })
pub const BeginShaderMode: fn(shader: Shader);

@c_import(.{ library = "raylib" })
pub const EndShaderMode: fn();

@c_import(.{ library = "raylib" })
pub const BeginBlendMode: fn(mode: c_int);

@c_import(.{ library = "raylib" })
pub const EndBlendMode: fn();

@c_import(.{ library = "raylib" })
pub const BeginScissorMode: fn(x: c_int, y: c_int, width: c_int, height: c_int);

@c_import(.{ library = "raylib" })
pub const EndScissorMode: fn();

@c_import(.{ library = "raylib" })
pub const BeginVrStereoMode: fn(config: VrStereoConfig);

@c_import(.{ library = "raylib" })
pub const EndVrStereoMode: fn();

@c_import(.{ library = "raylib" })
pub const LoadVrStereoConfig: fn(device: VrDeviceInfo) -> VrStereoConfig;

@c_import(.{ library = "raylib" })
pub const UnloadVrStereoConfig: fn(config: VrStereoConfig);

@c_import(.{ library = "raylib" })
pub const LoadShader: fn(vsFileName: ?*u8, fsFileName: ?*u8) -> Shader;

@c_import(.{ library = "raylib" })
pub const LoadShaderFromMemory: fn(vsCode: ?*u8, fsCode: ?*u8) -> Shader;

@c_import(.{ library = "raylib" })
pub const IsShaderValid: fn(shader: Shader) -> b8;

@c_import(.{ library = "raylib" })
pub const GetShaderLocation: fn(shader: Shader, uniformName: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetShaderLocationAttrib: fn(shader: Shader, attribName: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const SetShaderValue: fn(shader: Shader, locIndex: c_int, value: ?*u8, uniformType: c_int);

@c_import(.{ library = "raylib" })
pub const SetShaderValueV: fn(shader: Shader, locIndex: c_int, value: ?*u8, uniformType: c_int, count: c_int);

@c_import(.{ library = "raylib" })
pub const SetShaderValueMatrix: fn(shader: Shader, locIndex: c_int, mat: Matrix);

@c_import(.{ library = "raylib" })
pub const SetShaderValueTexture: fn(shader: Shader, locIndex: c_int, texture: Texture2D);

@c_import(.{ library = "raylib" })
pub const UnloadShader: fn(shader: Shader);

@c_import(.{ library = "raylib" })
pub const GetScreenToWorldRay: fn(position: Vector2, camera: Camera) -> Ray;

@c_import(.{ library = "raylib" })
pub const GetScreenToWorldRayEx: fn(position: Vector2, camera: Camera, width: c_int, height: c_int) -> Ray;

@c_import(.{ library = "raylib" })
pub const GetWorldToScreen: fn(position: Vector3, camera: Camera) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetWorldToScreenEx: fn(position: Vector3, camera: Camera, width: c_int, height: c_int) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetWorldToScreen2D: fn(position: Vector2, camera: Camera2D) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetScreenToWorld2D: fn(position: Vector2, camera: Camera2D) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetCameraMatrix: fn(camera: Camera) -> Matrix;

@c_import(.{ library = "raylib" })
pub const GetCameraMatrix2D: fn(camera: Camera2D) -> Matrix;

@c_import(.{ library = "raylib" })
pub const SetTargetFPS: fn(fps: c_int);

@c_import(.{ library = "raylib" })
pub const GetFrameTime: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const GetTime: fn() -> c_double;

@c_import(.{ library = "raylib" })
pub const GetFPS: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const SwapScreenBuffer: fn();

@c_import(.{ library = "raylib" })
pub const PollInputEvents: fn();

@c_import(.{ library = "raylib" })
pub const WaitTime: fn(seconds: c_double);

@c_import(.{ library = "raylib" })
pub const SetRandomSeed: fn(seed: c_uint);

@c_import(.{ library = "raylib" })
pub const GetRandomValue: fn(min: c_int, max: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const LoadRandomSequence: fn(count: c_uint, min: c_int, max: c_int) -> ?*mut c_int;

@c_import(.{ library = "raylib" })
pub const UnloadRandomSequence: fn(sequence: ?*mut c_int);

@c_import(.{ library = "raylib" })
pub const TakeScreenshot: fn(fileName: ?*u8);

@c_import(.{ library = "raylib" })
pub const SetConfigFlags: fn(flags: c_uint);

@c_import(.{ library = "raylib" })
pub const OpenURL: fn(url: ?*u8);

@c_import(.{ library = "raylib" })
pub const SetTraceLogLevel: fn(logLevel: c_int);

@c_import(.{ library = "raylib", variadic = true })
pub const TraceLog: fn(logLevel: c_int, text: ?*u8);

@c_import(.{ library = "raylib" })
pub const MemAlloc: fn(size: c_uint) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const MemRealloc: fn(ptr: ?*mut u8, size: c_uint) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const MemFree: fn(ptr: ?*mut u8);

@c_import(.{ library = "raylib" })
pub const LoadFileData: fn(fileName: ?*u8, dataSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const UnloadFileData: fn(data: ?*mut u8);

@c_import(.{ library = "raylib" })
pub const SaveFileData: fn(fileName: ?*u8, data: ?*u8, dataSize: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const ExportDataAsCode: fn(data: ?*u8, dataSize: c_int, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const LoadFileText: fn(fileName: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const UnloadFileText: fn(text: ?*mut u8);

@c_import(.{ library = "raylib" })
pub const SaveFileText: fn(fileName: ?*u8, text: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const SetLoadFileDataCallback: fn(callback: LoadFileDataCallback);

@c_import(.{ library = "raylib" })
pub const SetSaveFileDataCallback: fn(callback: SaveFileDataCallback);

@c_import(.{ library = "raylib" })
pub const SetLoadFileTextCallback: fn(callback: LoadFileTextCallback);

@c_import(.{ library = "raylib" })
pub const SetSaveFileTextCallback: fn(callback: SaveFileTextCallback);

@c_import(.{ library = "raylib" })
pub const FileRename: fn(fileName: ?*u8, fileRename: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileRemove: fn(fileName: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileCopy: fn(srcPath: ?*u8, dstPath: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileMove: fn(srcPath: ?*u8, dstPath: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileTextReplace: fn(fileName: ?*u8, search: ?*u8, replacement: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileTextFindIndex: fn(fileName: ?*u8, search: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const FileExists: fn(fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const DirectoryExists: fn(dirPath: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const IsFileExtension: fn(fileName: ?*u8, ext: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const IsFileHidden: fn(filePath: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const GetFileLength: fn(fileName: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetFileModTime: fn(fileName: ?*u8) -> c_long;

@c_import(.{ library = "raylib" })
pub const GetFileExtension: fn(fileName: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetFileName: fn(filePath: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetFileNameWithoutExt: fn(filePath: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetDirectoryPath: fn(filePath: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetPrevDirectoryPath: fn(dirPath: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetWorkingDirectory: fn() -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetApplicationDirectory: fn() -> ?*u8;

@c_import(.{ library = "raylib" })
pub const MakeDirectory: fn(dirPath: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const ChangeDirectory: fn(dirPath: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const IsPathFile: fn(path: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const IsPathDirectory: fn(path: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const IsPathAbsolute: fn(path: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const IsFileNameValid: fn(fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const LoadDirectoryFiles: fn(dirPath: ?*u8) -> FilePathList;

@c_import(.{ library = "raylib" })
pub const LoadDirectoryFilesEx: fn(basePath: ?*u8, filter: ?*u8, scanSubdirs: b8) -> FilePathList;

@c_import(.{ library = "raylib" })
pub const UnloadDirectoryFiles: fn(files: FilePathList);

@c_import(.{ library = "raylib" })
pub const IsFileDropped: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const LoadDroppedFiles: fn() -> FilePathList;

@c_import(.{ library = "raylib" })
pub const UnloadDroppedFiles: fn(files: FilePathList);

@c_import(.{ library = "raylib" })
pub const GetDirectoryFileCount: fn(dirPath: ?*u8) -> c_uint;

@c_import(.{ library = "raylib" })
pub const GetDirectoryFileCountEx: fn(basePath: ?*u8, filter: ?*u8, scanSubdirs: b8) -> c_uint;

@c_import(.{ library = "raylib" })
pub const CompressData: fn(data: ?*u8, dataSize: c_int, compDataSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const DecompressData: fn(compData: ?*u8, compDataSize: c_int, dataSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const EncodeDataBase64: fn(data: ?*u8, dataSize: c_int, outputSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const DecodeDataBase64: fn(text: ?*u8, outputSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const ComputeCRC32: fn(data: ?*u8, dataSize: c_int) -> c_uint;

@c_import(.{ library = "raylib" })
pub const ComputeMD5: fn(data: ?*u8, dataSize: c_int) -> ?*mut c_uint;

@c_import(.{ library = "raylib" })
pub const ComputeSHA1: fn(data: ?*u8, dataSize: c_int) -> ?*mut c_uint;

@c_import(.{ library = "raylib" })
pub const ComputeSHA256: fn(data: ?*u8, dataSize: c_int) -> ?*mut c_uint;

@c_import(.{ library = "raylib" })
pub const LoadAutomationEventList: fn(fileName: ?*u8) -> AutomationEventList;

@c_import(.{ library = "raylib" })
pub const UnloadAutomationEventList: fn(list: AutomationEventList);

@c_import(.{ library = "raylib" })
pub const ExportAutomationEventList: fn(list: AutomationEventList, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const SetAutomationEventList: fn(list: ?*mut AutomationEventList);

@c_import(.{ library = "raylib" })
pub const SetAutomationEventBaseFrame: fn(frame: c_int);

@c_import(.{ library = "raylib" })
pub const StartAutomationEventRecording: fn();

@c_import(.{ library = "raylib" })
pub const StopAutomationEventRecording: fn();

@c_import(.{ library = "raylib" })
pub const PlayAutomationEvent: fn(event: AutomationEvent);

@c_import(.{ library = "raylib" })
pub const IsKeyPressed: fn(key: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsKeyPressedRepeat: fn(key: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsKeyDown: fn(key: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsKeyReleased: fn(key: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsKeyUp: fn(key: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const GetKeyPressed: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetCharPressed: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetKeyName: fn(key: c_int) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const SetExitKey: fn(key: c_int);

@c_import(.{ library = "raylib" })
pub const IsGamepadAvailable: fn(gamepad: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const GetGamepadName: fn(gamepad: c_int) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const IsGamepadButtonPressed: fn(gamepad: c_int, button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsGamepadButtonDown: fn(gamepad: c_int, button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsGamepadButtonReleased: fn(gamepad: c_int, button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsGamepadButtonUp: fn(gamepad: c_int, button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const GetGamepadButtonPressed: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetGamepadAxisCount: fn(gamepad: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetGamepadAxisMovement: fn(gamepad: c_int, axis: c_int) -> c_float;

@c_import(.{ library = "raylib" })
pub const SetGamepadMappings: fn(mappings: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const SetGamepadVibration: fn(gamepad: c_int, leftMotor: c_float, rightMotor: c_float, duration: c_float);

@c_import(.{ library = "raylib" })
pub const IsMouseButtonPressed: fn(button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsMouseButtonDown: fn(button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsMouseButtonReleased: fn(button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const IsMouseButtonUp: fn(button: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const GetMouseX: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMouseY: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetMousePosition: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetMouseDelta: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const SetMousePosition: fn(x: c_int, y: c_int);

@c_import(.{ library = "raylib" })
pub const SetMouseOffset: fn(offsetX: c_int, offsetY: c_int);

@c_import(.{ library = "raylib" })
pub const SetMouseScale: fn(scaleX: c_float, scaleY: c_float);

@c_import(.{ library = "raylib" })
pub const GetMouseWheelMove: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const GetMouseWheelMoveV: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const SetMouseCursor: fn(cursor: c_int);

@c_import(.{ library = "raylib" })
pub const GetTouchX: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetTouchY: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetTouchPosition: fn(index: c_int) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetTouchPointId: fn(index: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetTouchPointCount: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const SetGesturesEnabled: fn(flags: c_uint);

@c_import(.{ library = "raylib" })
pub const IsGestureDetected: fn(gesture: c_uint) -> b8;

@c_import(.{ library = "raylib" })
pub const GetGestureDetected: fn() -> c_int;

@c_import(.{ library = "raylib" })
pub const GetGestureHoldDuration: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const GetGestureDragVector: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetGestureDragAngle: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const GetGesturePinchVector: fn() -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetGesturePinchAngle: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const UpdateCamera: fn(camera: ?*mut Camera, mode: c_int);

@c_import(.{ library = "raylib" })
pub const UpdateCameraPro: fn(camera: ?*mut Camera, movement: Vector3, rotation: Vector3, zoom: c_float);

@c_import(.{ library = "raylib" })
pub const SetShapesTexture: fn(texture: Texture2D, rec: Rectangle);

@c_import(.{ library = "raylib" })
pub const GetShapesTexture: fn() -> Texture2D;

@c_import(.{ library = "raylib" })
pub const GetShapesTextureRectangle: fn() -> Rectangle;

@c_import(.{ library = "raylib" })
pub const DrawPixel: fn(posX: c_int, posY: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawPixelV: fn(position: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLine: fn(startPosX: c_int, startPosY: c_int, endPosX: c_int, endPosY: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLineV: fn(startPos: Vector2, endPos: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLineEx: fn(startPos: Vector2, endPos: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLineStrip: fn(points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLineBezier: fn(startPos: Vector2, endPos: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawLineDashed: fn(startPos: Vector2, endPos: Vector2, dashSize: c_int, spaceSize: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangle: fn(v1: Vector2, v2: Vector2, v3: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleGradient: fn(v1: Vector2, v2: Vector2, v3: Vector2, c1: Color, c2: Color, c3: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleLines: fn(v1: Vector2, v2: Vector2, v3: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleLinesEx: fn(v1: Vector2, v2: Vector2, v3: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleFan: fn(points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleStrip: fn(points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangle: fn(posX: c_int, posY: c_int, width: c_int, height: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleV: fn(position: Vector2, size: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleRec: fn(rec: Rectangle, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectanglePro: fn(rec: Rectangle, origin: Vector2, rotation: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleGradientV: fn(posX: c_int, posY: c_int, width: c_int, height: c_int, top: Color, bottom: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleGradientH: fn(posX: c_int, posY: c_int, width: c_int, height: c_int, left: Color, right: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleGradientEx: fn(rec: Rectangle, col1: Color, col2: Color, col3: Color, col4: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleLines: fn(posX: c_int, posY: c_int, width: c_int, height: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleLinesEx: fn(rec: Rectangle, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleRounded: fn(rec: Rectangle, roundness: c_float, segments: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleRoundedLines: fn(rec: Rectangle, roundness: c_float, segments: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRectangleRoundedLinesEx: fn(
    rec: Rectangle,
    roundness: c_float,
    segments: c_int,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawPoly: fn(center: Vector2, sides: c_int, radius: c_float, rotation: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawPolyLines: fn(center: Vector2, sides: c_int, radius: c_float, rotation: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawPolyLinesEx: fn(
    center: Vector2,
    sides: c_int,
    radius: c_float,
    rotation: c_float,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCircle: fn(centerX: c_int, centerY: c_int, radius: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircleV: fn(center: Vector2, radius: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircleGradient: fn(center: Vector2, radius: c_float, inner: Color, outer: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircleSector: fn(
    center: Vector2,
    radius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCircleSectorLines: fn(
    center: Vector2,
    radius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCircleSectorLinesEx: fn(
    center: Vector2,
    radius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCircleLines: fn(centerX: c_int, centerY: c_int, radius: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircleLinesV: fn(center: Vector2, radius: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircleLinesEx: fn(center: Vector2, radius: c_float, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawEllipse: fn(centerX: c_int, centerY: c_int, radiusH: c_float, radiusV: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawEllipseV: fn(center: Vector2, radiusH: c_float, radiusV: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawEllipseLines: fn(centerX: c_int, centerY: c_int, radiusH: c_float, radiusV: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawEllipseLinesV: fn(center: Vector2, radiusH: c_float, radiusV: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawEllipseLinesEx: fn(center: Vector2, radiusH: c_float, radiusV: c_float, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRing: fn(
    center: Vector2,
    innerRadius: c_float,
    outerRadius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawRingLines: fn(
    center: Vector2,
    innerRadius: c_float,
    outerRadius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawRingLinesEx: fn(
    center: Vector2,
    innerRadius: c_float,
    outerRadius: c_float,
    startAngle: c_float,
    endAngle: c_float,
    segments: c_int,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawSplineLinear: fn(points: ?*Vector2, pointCount: c_int, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineBasis: fn(points: ?*Vector2, pointCount: c_int, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineCatmullRom: fn(points: ?*Vector2, pointCount: c_int, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineBezierQuadratic: fn(points: ?*Vector2, pointCount: c_int, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineBezierCubic: fn(points: ?*Vector2, pointCount: c_int, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineSegmentLinear: fn(p1: Vector2, p2: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineSegmentBasis: fn(p1: Vector2, p2: Vector2, p3: Vector2, p4: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineSegmentCatmullRom: fn(
    p1: Vector2,
    p2: Vector2,
    p3: Vector2,
    p4: Vector2,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawSplineSegmentBezierQuadratic: fn(p1: Vector2, c2: Vector2, p3: Vector2, thick: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSplineSegmentBezierCubic: fn(
    p1: Vector2,
    c2: Vector2,
    c3: Vector2,
    p4: Vector2,
    thick: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const GetSplinePointLinear: fn(startPos: Vector2, endPos: Vector2, t: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetSplinePointBasis: fn(p1: Vector2, p2: Vector2, p3: Vector2, p4: Vector2, t: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetSplinePointCatmullRom: fn(p1: Vector2, p2: Vector2, p3: Vector2, p4: Vector2, t: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetSplinePointBezierQuadratic: fn(p1: Vector2, c2: Vector2, p3: Vector2, t: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetSplinePointBezierCubic: fn(p1: Vector2, c2: Vector2, c3: Vector2, p4: Vector2, t: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const CheckCollisionRecs: fn(rec1: Rectangle, rec2: Rectangle) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionCircles: fn(center1: Vector2, radius1: c_float, center2: Vector2, radius2: c_float) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionCircleRec: fn(center: Vector2, radius: c_float, rec: Rectangle) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionCircleLine: fn(center: Vector2, radius: c_float, p1: Vector2, p2: Vector2) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionPointRec: fn(point: Vector2, rec: Rectangle) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionPointCircle: fn(point: Vector2, center: Vector2, radius: c_float) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionPointTriangle: fn(point: Vector2, p1: Vector2, p2: Vector2, p3: Vector2) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionPointLine: fn(point: Vector2, p1: Vector2, p2: Vector2, threshold: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionPointPoly: fn(point: Vector2, points: ?*Vector2, pointCount: c_int) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionLines: fn(
    startPos1: Vector2,
    endPos1: Vector2,
    startPos2: Vector2,
    endPos2: Vector2,
    collisionPoint: ?*mut Vector2,
) -> b8;

@c_import(.{ library = "raylib" })
pub const GetCollisionRec: fn(rec1: Rectangle, rec2: Rectangle) -> Rectangle;

@c_import(.{ library = "raylib" })
pub const LoadImage: fn(fileName: ?*u8) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageRaw: fn(fileName: ?*u8, width: c_int, height: c_int, format: c_int, headerSize: c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageAnim: fn(fileName: ?*u8, frames: ?*mut c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageAnimFromMemory: fn(fileType: ?*u8, fileData: ?*u8, dataSize: c_int, frames: ?*mut c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageFromMemory: fn(fileType: ?*u8, fileData: ?*u8, dataSize: c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageFromTexture: fn(texture: Texture2D) -> Image;

@c_import(.{ library = "raylib" })
pub const LoadImageFromScreen: fn() -> Image;

@c_import(.{ library = "raylib" })
pub const IsImageValid: fn(image: Image) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadImage: fn(image: Image);

@c_import(.{ library = "raylib" })
pub const ExportImage: fn(image: Image, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const ExportImageToMemory: fn(image: Image, fileType: ?*u8, fileSize: ?*mut c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const ExportImageAsCode: fn(image: Image, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const GenImageColor: fn(width: c_int, height: c_int, color: Color) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageGradientLinear: fn(width: c_int, height: c_int, direction: c_int, start: Color, end: Color) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageGradientRadial: fn(
    width: c_int,
    height: c_int,
    density: c_float,
    inner: Color,
    outer: Color,
) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageGradientSquare: fn(
    width: c_int,
    height: c_int,
    density: c_float,
    inner: Color,
    outer: Color,
) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageChecked: fn(
    width: c_int,
    height: c_int,
    checksX: c_int,
    checksY: c_int,
    col1: Color,
    col2: Color,
) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageWhiteNoise: fn(width: c_int, height: c_int, factor: c_float) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImagePerlinNoise: fn(width: c_int, height: c_int, offsetX: c_int, offsetY: c_int, scale: c_float) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageCellular: fn(width: c_int, height: c_int, tileSize: c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const GenImageText: fn(width: c_int, height: c_int, text: ?*u8) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageCopy: fn(image: Image) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageFromImage: fn(image: Image, rec: Rectangle) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageFromChannel: fn(image: Image, selectedChannel: c_int) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageText: fn(text: ?*u8, fontSize: c_int, color: Color) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageTextEx: fn(font: Font, text: ?*u8, fontSize: c_float, spacing: c_float, tint: Color) -> Image;

@c_import(.{ library = "raylib" })
pub const ImageFormat: fn(image: ?*mut Image, newFormat: c_int);

@c_import(.{ library = "raylib" })
pub const ImageToPOT: fn(image: ?*mut Image, fill: Color);

@c_import(.{ library = "raylib" })
pub const ImageCrop: fn(image: ?*mut Image, crop: Rectangle);

@c_import(.{ library = "raylib" })
pub const ImageAlphaCrop: fn(image: ?*mut Image, threshold: c_float);

@c_import(.{ library = "raylib" })
pub const ImageAlphaClear: fn(image: ?*mut Image, color: Color, threshold: c_float);

@c_import(.{ library = "raylib" })
pub const ImageAlphaMask: fn(image: ?*mut Image, alphaMask: Image);

@c_import(.{ library = "raylib" })
pub const ImageAlphaPremultiply: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageBlurGaussian: fn(image: ?*mut Image, blurSize: c_int);

@c_import(.{ library = "raylib" })
pub const ImageKernelConvolution: fn(image: ?*mut Image, kernel: ?*c_float, kernelSize: c_int);

@c_import(.{ library = "raylib" })
pub const ImageResize: fn(image: ?*mut Image, newWidth: c_int, newHeight: c_int);

@c_import(.{ library = "raylib" })
pub const ImageResizeNN: fn(image: ?*mut Image, newWidth: c_int, newHeight: c_int);

@c_import(.{ library = "raylib" })
pub const ImageResizeCanvas: fn(
    image: ?*mut Image,
    newWidth: c_int,
    newHeight: c_int,
    offsetX: c_int,
    offsetY: c_int,
    fill: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageMipmaps: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageDither: fn(image: ?*mut Image, rBpp: c_int, gBpp: c_int, bBpp: c_int, aBpp: c_int);

@c_import(.{ library = "raylib" })
pub const ImageFlipVertical: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageFlipHorizontal: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageRotate: fn(image: ?*mut Image, degrees: c_int);

@c_import(.{ library = "raylib" })
pub const ImageRotateCW: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageRotateCCW: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageColorTint: fn(image: ?*mut Image, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageColorInvert: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageColorGrayscale: fn(image: ?*mut Image);

@c_import(.{ library = "raylib" })
pub const ImageColorContrast: fn(image: ?*mut Image, contrast: c_int);

@c_import(.{ library = "raylib" })
pub const ImageColorBrightness: fn(image: ?*mut Image, brightness: c_int);

@c_import(.{ library = "raylib" })
pub const ImageColorReplace: fn(image: ?*mut Image, color: Color, replace: Color);

@c_import(.{ library = "raylib" })
pub const LoadImageColors: fn(image: Image) -> ?*mut Color;

@c_import(.{ library = "raylib" })
pub const LoadImagePalette: fn(image: Image, maxPaletteSize: c_int, colorCount: ?*mut c_int) -> ?*mut Color;

@c_import(.{ library = "raylib" })
pub const UnloadImageColors: fn(colors: ?*mut Color);

@c_import(.{ library = "raylib" })
pub const UnloadImagePalette: fn(colors: ?*mut Color);

@c_import(.{ library = "raylib" })
pub const GetImageAlphaBorder: fn(image: Image, threshold: c_float) -> Rectangle;

@c_import(.{ library = "raylib" })
pub const GetImageColor: fn(image: Image, x: c_int, y: c_int) -> Color;

@c_import(.{ library = "raylib" })
pub const ImageClearBackground: fn(dst: ?*mut Image, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawPixel: fn(dst: ?*mut Image, posX: c_int, posY: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawPixelV: fn(dst: ?*mut Image, position: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawLine: fn(
    dst: ?*mut Image,
    startPosX: c_int,
    startPosY: c_int,
    endPosX: c_int,
    endPosY: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawLineV: fn(dst: ?*mut Image, start: Vector2, end: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawLineEx: fn(dst: ?*mut Image, start: Vector2, end: Vector2, thick: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawLineStrip: fn(dst: ?*mut Image, points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawTriangle: fn(dst: ?*mut Image, v1: Vector2, v2: Vector2, v3: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawTriangleGradient: fn(
    dst: ?*mut Image,
    v1: Vector2,
    v2: Vector2,
    v3: Vector2,
    c1: Color,
    c2: Color,
    c3: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawTriangleLines: fn(dst: ?*mut Image, v1: Vector2, v2: Vector2, v3: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawTriangleFan: fn(dst: ?*mut Image, points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawTriangleStrip: fn(dst: ?*mut Image, points: ?*Vector2, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangle: fn(dst: ?*mut Image, posX: c_int, posY: c_int, width: c_int, height: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangleV: fn(dst: ?*mut Image, position: Vector2, size: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangleRec: fn(dst: ?*mut Image, rec: Rectangle, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectanglePro: fn(dst: ?*mut Image, rec: Rectangle, origin: Vector2, rotation: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangleLines: fn(
    dst: ?*mut Image,
    posX: c_int,
    posY: c_int,
    width: c_int,
    height: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangleLinesEx: fn(dst: ?*mut Image, rec: Rectangle, thick: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawRectangleGradientEx: fn(
    dst: ?*mut Image,
    rec: Rectangle,
    col1: Color,
    col2: Color,
    col3: Color,
    col4: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawCircle: fn(dst: ?*mut Image, centerX: c_int, centerY: c_int, radius: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawCircleV: fn(dst: ?*mut Image, center: Vector2, radius: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawCircleLines: fn(dst: ?*mut Image, centerX: c_int, centerY: c_int, radius: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawCircleLinesV: fn(dst: ?*mut Image, center: Vector2, radius: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawCircleGradient: fn(dst: ?*mut Image, center: Vector2, radius: c_float, inner: Color, outer: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawImage: fn(dst: ?*mut Image, src: Image, posX: c_int, posY: c_int, tint: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawImageEx: fn(
    dst: ?*mut Image,
    src: Image,
    position: Vector2,
    rotation: c_float,
    scale: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawImageRec: fn(dst: ?*mut Image, src: Image, srcRec: Rectangle, position: Vector2, tint: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawImagePro: fn(
    dst: ?*mut Image,
    src: Image,
    srcRec: Rectangle,
    dstRec: Rectangle,
    origin: Vector2,
    rotation: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawText: fn(dst: ?*mut Image, text: ?*u8, posX: c_int, posY: c_int, fontSize: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const ImageDrawTextEx: fn(
    dst: ?*mut Image,
    font: Font,
    text: ?*u8,
    position: Vector2,
    fontSize: c_float,
    spacing: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const ImageDrawTextPro: fn(
    dst: ?*mut Image,
    font: Font,
    text: ?*u8,
    position: Vector2,
    origin: Vector2,
    rotation: c_float,
    fontSize: c_float,
    spacing: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const LoadTexture: fn(fileName: ?*u8) -> Texture2D;

@c_import(.{ library = "raylib" })
pub const LoadTextureFromImage: fn(image: Image) -> Texture2D;

@c_import(.{ library = "raylib" })
pub const LoadTextureCubemap: fn(image: Image, layout: c_int) -> TextureCubemap;

@c_import(.{ library = "raylib" })
pub const LoadRenderTexture: fn(width: c_int, height: c_int) -> RenderTexture2D;

@c_import(.{ library = "raylib" })
pub const LoadRenderTextureEx: fn(width: c_int, height: c_int, format: c_int) -> RenderTexture2D;

@c_import(.{ library = "raylib" })
pub const IsTextureValid: fn(texture: Texture2D) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadTexture: fn(texture: Texture2D);

@c_import(.{ library = "raylib" })
pub const IsRenderTextureValid: fn(target: RenderTexture2D) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadRenderTexture: fn(target: RenderTexture2D);

@c_import(.{ library = "raylib" })
pub const UpdateTexture: fn(texture: Texture2D, pixels: ?*u8);

@c_import(.{ library = "raylib" })
pub const UpdateTextureRec: fn(texture: Texture2D, rec: Rectangle, pixels: ?*u8);

@c_import(.{ library = "raylib" })
pub const GenTextureMipmaps: fn(texture: ?*mut Texture2D);

@c_import(.{ library = "raylib" })
pub const SetTextureFilter: fn(texture: Texture2D, filter: c_int);

@c_import(.{ library = "raylib" })
pub const SetTextureWrap: fn(texture: Texture2D, wrap: c_int);

@c_import(.{ library = "raylib" })
pub const DrawTexture: fn(texture: Texture2D, posX: c_int, posY: c_int, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextureV: fn(texture: Texture2D, position: Vector2, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextureEx: fn(texture: Texture2D, position: Vector2, rotation: c_float, scale: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextureRec: fn(texture: Texture2D, rec: Rectangle, position: Vector2, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTexturePro: fn(
    texture: Texture2D,
    srcrec: Rectangle,
    dstrec: Rectangle,
    origin: Vector2,
    rotation: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawTextureNPatch: fn(
    texture: Texture2D,
    nPatchInfo: NPatchInfo,
    dstrec: Rectangle,
    origin: Vector2,
    rotation: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const ColorIsEqual: fn(col1: Color, col2: Color) -> b8;

@c_import(.{ library = "raylib" })
pub const Fade: fn(color: Color, alpha: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorToInt: fn(color: Color) -> c_int;

@c_import(.{ library = "raylib" })
pub const ColorNormalize: fn(color: Color) -> Vector4;

@c_import(.{ library = "raylib" })
pub const ColorFromNormalized: fn(normalized: Vector4) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorToHSV: fn(color: Color) -> Vector3;

@c_import(.{ library = "raylib" })
pub const ColorFromHSV: fn(hue: c_float, saturation: c_float, value: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorTint: fn(color: Color, tint: Color) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorBrightness: fn(color: Color, factor: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorContrast: fn(color: Color, contrast: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorAlpha: fn(color: Color, alpha: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorAlphaBlend: fn(dst: Color, src: Color, tint: Color) -> Color;

@c_import(.{ library = "raylib" })
pub const ColorLerp: fn(color1: Color, color2: Color, factor: c_float) -> Color;

@c_import(.{ library = "raylib" })
pub const GetColor: fn(hexValue: c_uint) -> Color;

@c_import(.{ library = "raylib" })
pub const GetPixelColor: fn(srcPtr: ?*u8, format: c_int) -> Color;

@c_import(.{ library = "raylib" })
pub const SetPixelColor: fn(dstPtr: ?*mut u8, color: Color, format: c_int);

@c_import(.{ library = "raylib" })
pub const GetPixelDataSize: fn(width: c_int, height: c_int, format: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetFontDefault: fn() -> Font;

@c_import(.{ library = "raylib" })
pub const LoadFont: fn(fileName: ?*u8) -> Font;

@c_import(.{ library = "raylib" })
pub const LoadFontEx: fn(fileName: ?*u8, fontSize: c_int, codepoints: ?*c_int, codepointCount: c_int) -> Font;

@c_import(.{ library = "raylib" })
pub const LoadFontFromImage: fn(image: Image, key: Color, firstChar: c_int) -> Font;

@c_import(.{ library = "raylib" })
pub const LoadFontFromMemory: fn(
    fileType: ?*u8,
    fileData: ?*u8,
    dataSize: c_int,
    fontSize: c_int,
    codepoints: ?*c_int,
    codepointCount: c_int,
) -> Font;

@c_import(.{ library = "raylib" })
pub const IsFontValid: fn(font: Font) -> b8;

@c_import(.{ library = "raylib" })
pub const LoadFontData: fn(
    fileData: ?*u8,
    dataSize: c_int,
    fontSize: c_int,
    codepoints: ?*c_int,
    codepointCount: c_int,
    type: c_int,
    glyphCount: ?*mut c_int,
) -> ?*mut GlyphInfo;

@c_import(.{ library = "raylib" })
pub const GenImageFontAtlas: fn(
    glyphs: ?*GlyphInfo,
    glyphRecs: ?*mut ?*mut Rectangle,
    glyphCount: c_int,
    fontSize: c_int,
    padding: c_int,
    packMethod: c_int,
) -> Image;

@c_import(.{ library = "raylib" })
pub const UnloadFontData: fn(glyphs: ?*mut GlyphInfo, glyphCount: c_int);

@c_import(.{ library = "raylib" })
pub const UnloadFont: fn(font: Font);

@c_import(.{ library = "raylib" })
pub const ExportFontAsCode: fn(font: Font, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const DrawFPS: fn(posX: c_int, posY: c_int);

@c_import(.{ library = "raylib" })
pub const DrawText: fn(text: ?*u8, posX: c_int, posY: c_int, fontSize: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextEx: fn(font: Font, text: ?*u8, position: Vector2, fontSize: c_float, spacing: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextPro: fn(
    font: Font,
    text: ?*u8,
    position: Vector2,
    origin: Vector2,
    rotation: c_float,
    fontSize: c_float,
    spacing: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawTextCodepoint: fn(font: Font, codepoint: c_int, position: Vector2, fontSize: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawTextCodepoints: fn(
    font: Font,
    codepoints: ?*c_int,
    codepointCount: c_int,
    position: Vector2,
    fontSize: c_float,
    spacing: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const SetTextLineSpacing: fn(spacing: c_int);

@c_import(.{ library = "raylib" })
pub const MeasureText: fn(text: ?*u8, fontSize: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const MeasureTextEx: fn(font: Font, text: ?*u8, fontSize: c_float, spacing: c_float) -> Vector2;

@c_import(.{ library = "raylib" })
pub const MeasureTextCodepoints: fn(
    font: Font,
    codepoints: ?*c_int,
    length: c_int,
    fontSize: c_float,
    spacing: c_float,
) -> Vector2;

@c_import(.{ library = "raylib" })
pub const GetGlyphIndex: fn(font: Font, codepoint: c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetGlyphInfo: fn(font: Font, codepoint: c_int) -> GlyphInfo;

@c_import(.{ library = "raylib" })
pub const GetGlyphAtlasRec: fn(font: Font, codepoint: c_int) -> Rectangle;

@c_import(.{ library = "raylib" })
pub const LoadUTF8: fn(codepoints: ?*c_int, length: c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const UnloadUTF8: fn(text: ?*mut u8);

@c_import(.{ library = "raylib" })
pub const LoadCodepoints: fn(text: ?*u8, count: ?*mut c_int) -> ?*mut c_int;

@c_import(.{ library = "raylib" })
pub const UnloadCodepoints: fn(codepoints: ?*mut c_int);

@c_import(.{ library = "raylib" })
pub const GetCodepointCount: fn(text: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetCodepoint: fn(text: ?*u8, codepointSize: ?*mut c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetCodepointNext: fn(text: ?*u8, codepointSize: ?*mut c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const GetCodepointPrevious: fn(text: ?*u8, codepointSize: ?*mut c_int) -> c_int;

@c_import(.{ library = "raylib" })
pub const CodepointToUTF8: fn(codepoint: c_int, utf8Size: ?*mut c_int) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const LoadTextLines: fn(text: ?*u8, count: ?*mut c_int) -> ?*mut ?*mut u8;

@c_import(.{ library = "raylib" })
pub const UnloadTextLines: fn(text: ?*mut ?*mut u8, lineCount: c_int);

@c_import(.{ library = "raylib" })
pub const TextCopy: fn(dst: ?*mut u8, src: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const TextIsEqual: fn(text1: ?*u8, text2: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const TextLength: fn(text: ?*u8) -> c_uint;

@c_import(.{ library = "raylib", variadic = true })
pub const TextFormat: fn(text: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const TextSubtext: fn(text: ?*u8, position: c_int, length: c_int) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const TextRemoveSpaces: fn(text: ?*u8) -> ?*u8;

@c_import(.{ library = "raylib" })
pub const GetTextBetween: fn(text: ?*u8, begin: ?*u8, end: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextReplace: fn(text: ?*u8, search: ?*u8, replacement: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextReplaceAlloc: fn(text: ?*u8, search: ?*u8, replacement: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextReplaceBetween: fn(text: ?*u8, begin: ?*u8, end: ?*u8, replacement: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextReplaceBetweenAlloc: fn(text: ?*u8, begin: ?*u8, end: ?*u8, replacement: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextInsert: fn(text: ?*u8, insert: ?*u8, position: c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextInsertAlloc: fn(text: ?*u8, insert: ?*u8, position: c_int) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextJoin: fn(textList: ?*mut ?*mut u8, count: c_int, delimiter: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextSplit: fn(text: ?*u8, delimiter: c_char, count: ?*mut c_int) -> ?*mut ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextAppend: fn(text: ?*mut u8, append: ?*u8, position: ?*mut c_int);

@c_import(.{ library = "raylib" })
pub const TextFindIndex: fn(text: ?*u8, search: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const TextToUpper: fn(text: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextToLower: fn(text: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextToPascal: fn(text: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextToSnake: fn(text: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextToCamel: fn(text: ?*u8) -> ?*mut u8;

@c_import(.{ library = "raylib" })
pub const TextToInteger: fn(text: ?*u8) -> c_int;

@c_import(.{ library = "raylib" })
pub const TextToFloat: fn(text: ?*u8) -> c_float;

@c_import(.{ library = "raylib" })
pub const DrawLine3D: fn(startPos: Vector3, endPos: Vector3, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawPoint3D: fn(position: Vector3, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCircle3D: fn(
    center: Vector3,
    radius: c_float,
    rotationAxis: Vector3,
    rotationAngle: c_float,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawTriangle3D: fn(v1: Vector3, v2: Vector3, v3: Vector3, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawTriangleStrip3D: fn(points: ?*Vector3, pointCount: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCube: fn(position: Vector3, width: c_float, height: c_float, length: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCubeV: fn(position: Vector3, size: Vector3, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCubeWires: fn(position: Vector3, width: c_float, height: c_float, length: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCubeWiresV: fn(position: Vector3, size: Vector3, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSphere: fn(centerPos: Vector3, radius: c_float, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSphereEx: fn(centerPos: Vector3, radius: c_float, rings: c_int, slices: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawSphereWires: fn(centerPos: Vector3, radius: c_float, rings: c_int, slices: c_int, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawCylinder: fn(
    position: Vector3,
    radiusTop: c_float,
    radiusBottom: c_float,
    height: c_float,
    sides: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCylinderEx: fn(
    startPos: Vector3,
    endPos: Vector3,
    startRadius: c_float,
    endRadius: c_float,
    sides: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCylinderWires: fn(
    position: Vector3,
    radiusTop: c_float,
    radiusBottom: c_float,
    height: c_float,
    sides: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCylinderWiresEx: fn(
    startPos: Vector3,
    endPos: Vector3,
    startRadius: c_float,
    endRadius: c_float,
    sides: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCapsule: fn(
    startPos: Vector3,
    endPos: Vector3,
    radius: c_float,
    rings: c_int,
    slices: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawCapsuleWires: fn(
    startPos: Vector3,
    endPos: Vector3,
    radius: c_float,
    rings: c_int,
    slices: c_int,
    color: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawPlane: fn(centerPos: Vector3, size: Vector2, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawRay: fn(ray: Ray, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawGrid: fn(slices: c_int, spacing: c_float);

@c_import(.{ library = "raylib" })
pub const LoadModel: fn(fileName: ?*u8) -> Model;

@c_import(.{ library = "raylib" })
pub const LoadModelFromMesh: fn(mesh: Mesh) -> Model;

@c_import(.{ library = "raylib" })
pub const IsModelValid: fn(model: Model) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadModel: fn(model: Model);

@c_import(.{ library = "raylib" })
pub const GetModelBoundingBox: fn(model: Model) -> BoundingBox;

@c_import(.{ library = "raylib" })
pub const DrawModel: fn(model: Model, position: Vector3, scale: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawModelEx: fn(
    model: Model,
    position: Vector3,
    rotationAxis: Vector3,
    rotationAngle: c_float,
    scale: Vector3,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawModelWires: fn(model: Model, position: Vector3, scale: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawModelWiresEx: fn(
    model: Model,
    position: Vector3,
    rotationAxis: Vector3,
    rotationAngle: c_float,
    scale: Vector3,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawBoundingBox: fn(box: BoundingBox, color: Color);

@c_import(.{ library = "raylib" })
pub const DrawBillboard: fn(camera: Camera, texture: Texture2D, position: Vector3, scale: c_float, tint: Color);

@c_import(.{ library = "raylib" })
pub const DrawBillboardRec: fn(
    camera: Camera,
    texture: Texture2D,
    rec: Rectangle,
    position: Vector3,
    size: Vector2,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const DrawBillboardPro: fn(
    camera: Camera,
    texture: Texture2D,
    rec: Rectangle,
    position: Vector3,
    up: Vector3,
    size: Vector2,
    origin: Vector2,
    rotation: c_float,
    tint: Color,
);

@c_import(.{ library = "raylib" })
pub const UploadMesh: fn(mesh: ?*mut Mesh, dynamic: b8);

@c_import(.{ library = "raylib" })
pub const UpdateMeshBuffer: fn(mesh: Mesh, index: c_int, data: ?*u8, dataSize: c_int, offset: c_int);

@c_import(.{ library = "raylib" })
pub const UnloadMesh: fn(mesh: Mesh);

@c_import(.{ library = "raylib" })
pub const DrawMesh: fn(mesh: Mesh, material: Material, transform: Matrix);

@c_import(.{ library = "raylib" })
pub const DrawMeshInstanced: fn(mesh: Mesh, material: Material, transforms: ?*Matrix, instances: c_int);

@c_import(.{ library = "raylib" })
pub const GetMeshBoundingBox: fn(mesh: Mesh) -> BoundingBox;

@c_import(.{ library = "raylib" })
pub const GenMeshTangents: fn(mesh: ?*mut Mesh);

@c_import(.{ library = "raylib" })
pub const ExportMesh: fn(mesh: Mesh, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const ExportMeshAsCode: fn(mesh: Mesh, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const GenMeshPoly: fn(sides: c_int, radius: c_float) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshPlane: fn(width: c_float, length: c_float, resX: c_int, resZ: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshCube: fn(width: c_float, height: c_float, length: c_float) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshSphere: fn(radius: c_float, rings: c_int, slices: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshHemiSphere: fn(radius: c_float, rings: c_int, slices: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshCylinder: fn(radius: c_float, height: c_float, slices: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshCone: fn(radius: c_float, height: c_float, slices: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshTorus: fn(radius: c_float, size: c_float, radSeg: c_int, sides: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshKnot: fn(radius: c_float, size: c_float, radSeg: c_int, sides: c_int) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshHeightmap: fn(heightmap: Image, size: Vector3) -> Mesh;

@c_import(.{ library = "raylib" })
pub const GenMeshCubicmap: fn(cubicmap: Image, cubeSize: Vector3) -> Mesh;

@c_import(.{ library = "raylib" })
pub const LoadMaterials: fn(fileName: ?*u8, materialCount: ?*mut c_int) -> ?*mut Material;

@c_import(.{ library = "raylib" })
pub const LoadMaterialDefault: fn() -> Material;

@c_import(.{ library = "raylib" })
pub const IsMaterialValid: fn(material: Material) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadMaterial: fn(material: Material);

@c_import(.{ library = "raylib" })
pub const SetMaterialTexture: fn(material: ?*mut Material, mapType: c_int, texture: Texture2D);

@c_import(.{ library = "raylib" })
pub const SetModelMeshMaterial: fn(model: ?*mut Model, meshId: c_int, materialId: c_int);

@c_import(.{ library = "raylib" })
pub const LoadModelAnimations: fn(fileName: ?*u8, animCount: ?*mut c_int) -> ?*mut ModelAnimation;

@c_import(.{ library = "raylib" })
pub const UpdateModelAnimation: fn(model: Model, anim: ModelAnimation, frame: c_float);

@c_import(.{ library = "raylib" })
pub const UpdateModelAnimationEx: fn(
    model: Model,
    animA: ModelAnimation,
    frameA: c_float,
    animB: ModelAnimation,
    frameB: c_float,
    blend: c_float,
);

@c_import(.{ library = "raylib" })
pub const UnloadModelAnimations: fn(animations: ?*mut ModelAnimation, animCount: c_int);

@c_import(.{ library = "raylib" })
pub const IsModelAnimationValid: fn(model: Model, anim: ModelAnimation) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionSpheres: fn(center1: Vector3, radius1: c_float, center2: Vector3, radius2: c_float) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionBoxes: fn(box1: BoundingBox, box2: BoundingBox) -> b8;

@c_import(.{ library = "raylib" })
pub const CheckCollisionBoxSphere: fn(box: BoundingBox, center: Vector3, radius: c_float) -> b8;

@c_import(.{ library = "raylib" })
pub const GetRayCollisionSphere: fn(ray: Ray, center: Vector3, radius: c_float) -> RayCollision;

@c_import(.{ library = "raylib" })
pub const GetRayCollisionBox: fn(ray: Ray, box: BoundingBox) -> RayCollision;

@c_import(.{ library = "raylib" })
pub const GetRayCollisionMesh: fn(ray: Ray, mesh: Mesh, transform: Matrix) -> RayCollision;

@c_import(.{ library = "raylib" })
pub const GetRayCollisionTriangle: fn(ray: Ray, p1: Vector3, p2: Vector3, p3: Vector3) -> RayCollision;

@c_import(.{ library = "raylib" })
pub const GetRayCollisionQuad: fn(ray: Ray, p1: Vector3, p2: Vector3, p3: Vector3, p4: Vector3) -> RayCollision;

pub const AudioCallback := ?c_fn(fn(argument_0: ?*mut u8, argument_1: c_uint));

@c_import(.{ library = "raylib" })
pub const InitAudioDevice: fn();

@c_import(.{ library = "raylib" })
pub const CloseAudioDevice: fn();

@c_import(.{ library = "raylib" })
pub const IsAudioDeviceReady: fn() -> b8;

@c_import(.{ library = "raylib" })
pub const SetMasterVolume: fn(volume: c_float);

@c_import(.{ library = "raylib" })
pub const GetMasterVolume: fn() -> c_float;

@c_import(.{ library = "raylib" })
pub const LoadWave: fn(fileName: ?*u8) -> Wave;

@c_import(.{ library = "raylib" })
pub const LoadWaveFromMemory: fn(fileType: ?*u8, fileData: ?*u8, dataSize: c_int) -> Wave;

@c_import(.{ library = "raylib" })
pub const IsWaveValid: fn(wave: Wave) -> b8;

@c_import(.{ library = "raylib" })
pub const LoadSound: fn(fileName: ?*u8) -> Sound;

@c_import(.{ library = "raylib" })
pub const LoadSoundFromWave: fn(wave: Wave) -> Sound;

@c_import(.{ library = "raylib" })
pub const LoadSoundAlias: fn(source: Sound) -> Sound;

@c_import(.{ library = "raylib" })
pub const IsSoundValid: fn(sound: Sound) -> b8;

@c_import(.{ library = "raylib" })
pub const UpdateSound: fn(sound: Sound, data: ?*u8, frameCount: c_int);

@c_import(.{ library = "raylib" })
pub const UnloadWave: fn(wave: Wave);

@c_import(.{ library = "raylib" })
pub const UnloadSound: fn(sound: Sound);

@c_import(.{ library = "raylib" })
pub const UnloadSoundAlias: fn(alias: Sound);

@c_import(.{ library = "raylib" })
pub const ExportWave: fn(wave: Wave, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const ExportWaveAsCode: fn(wave: Wave, fileName: ?*u8) -> b8;

@c_import(.{ library = "raylib" })
pub const PlaySound: fn(sound: Sound);

@c_import(.{ library = "raylib" })
pub const StopSound: fn(sound: Sound);

@c_import(.{ library = "raylib" })
pub const PauseSound: fn(sound: Sound);

@c_import(.{ library = "raylib" })
pub const ResumeSound: fn(sound: Sound);

@c_import(.{ library = "raylib" })
pub const IsSoundPlaying: fn(sound: Sound) -> b8;

@c_import(.{ library = "raylib" })
pub const SetSoundVolume: fn(sound: Sound, volume: c_float);

@c_import(.{ library = "raylib" })
pub const SetSoundPitch: fn(sound: Sound, pitch: c_float);

@c_import(.{ library = "raylib" })
pub const SetSoundPan: fn(sound: Sound, pan: c_float);

@c_import(.{ library = "raylib" })
pub const WaveCopy: fn(wave: Wave) -> Wave;

@c_import(.{ library = "raylib" })
pub const WaveCrop: fn(wave: ?*mut Wave, initFrame: c_int, finalFrame: c_int);

@c_import(.{ library = "raylib" })
pub const WaveFormat: fn(wave: ?*mut Wave, sampleRate: c_int, sampleSize: c_int, channels: c_int);

@c_import(.{ library = "raylib" })
pub const LoadWaveSamples: fn(wave: Wave) -> ?*mut c_float;

@c_import(.{ library = "raylib" })
pub const UnloadWaveSamples: fn(samples: ?*mut c_float);

@c_import(.{ library = "raylib" })
pub const LoadMusicStream: fn(fileName: ?*u8) -> Music;

@c_import(.{ library = "raylib" })
pub const LoadMusicStreamFromMemory: fn(fileType: ?*u8, data: ?*u8, dataSize: c_int) -> Music;

@c_import(.{ library = "raylib" })
pub const IsMusicValid: fn(music: Music) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const PlayMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const IsMusicStreamPlaying: fn(music: Music) -> b8;

@c_import(.{ library = "raylib" })
pub const UpdateMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const StopMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const PauseMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const ResumeMusicStream: fn(music: Music);

@c_import(.{ library = "raylib" })
pub const SeekMusicStream: fn(music: Music, position: c_float);

@c_import(.{ library = "raylib" })
pub const SetMusicVolume: fn(music: Music, volume: c_float);

@c_import(.{ library = "raylib" })
pub const SetMusicPitch: fn(music: Music, pitch: c_float);

@c_import(.{ library = "raylib" })
pub const SetMusicPan: fn(music: Music, pan: c_float);

@c_import(.{ library = "raylib" })
pub const GetMusicTimeLength: fn(music: Music) -> c_float;

@c_import(.{ library = "raylib" })
pub const GetMusicTimePlayed: fn(music: Music) -> c_float;

@c_import(.{ library = "raylib" })
pub const LoadAudioStream: fn(sampleRate: c_uint, sampleSize: c_uint, channels: c_uint) -> AudioStream;

@c_import(.{ library = "raylib" })
pub const IsAudioStreamValid: fn(stream: AudioStream) -> b8;

@c_import(.{ library = "raylib" })
pub const UnloadAudioStream: fn(stream: AudioStream);

@c_import(.{ library = "raylib" })
pub const UpdateAudioStream: fn(stream: AudioStream, data: ?*u8, frameCount: c_int);

@c_import(.{ library = "raylib" })
pub const IsAudioStreamProcessed: fn(stream: AudioStream) -> b8;

@c_import(.{ library = "raylib" })
pub const PlayAudioStream: fn(stream: AudioStream);

@c_import(.{ library = "raylib" })
pub const PauseAudioStream: fn(stream: AudioStream);

@c_import(.{ library = "raylib" })
pub const ResumeAudioStream: fn(stream: AudioStream);

@c_import(.{ library = "raylib" })
pub const IsAudioStreamPlaying: fn(stream: AudioStream) -> b8;

@c_import(.{ library = "raylib" })
pub const StopAudioStream: fn(stream: AudioStream);

@c_import(.{ library = "raylib" })
pub const SetAudioStreamVolume: fn(stream: AudioStream, volume: c_float);

@c_import(.{ library = "raylib" })
pub const SetAudioStreamPitch: fn(stream: AudioStream, pitch: c_float);

@c_import(.{ library = "raylib" })
pub const SetAudioStreamPan: fn(stream: AudioStream, pan: c_float);

@c_import(.{ library = "raylib" })
pub const SetAudioStreamBufferSizeDefault: fn(size: c_int);

@c_import(.{ library = "raylib" })
pub const SetAudioStreamCallback: fn(stream: AudioStream, callback: AudioCallback);

@c_import(.{ library = "raylib" })
pub const AttachAudioStreamProcessor: fn(stream: AudioStream, processor: AudioCallback);

@c_import(.{ library = "raylib" })
pub const DetachAudioStreamProcessor: fn(stream: AudioStream, processor: AudioCallback);

@c_import(.{ library = "raylib" })
pub const AttachAudioMixedProcessor: fn(processor: AudioCallback);

@c_import(.{ library = "raylib" })
pub const DetachAudioMixedProcessor: fn(processor: AudioCallback);
