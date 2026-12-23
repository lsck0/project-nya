// Runs shaders of `codegen_spirv` through SDL's GPU API without a window, for `body.rs`:
//
//   run compute <module> <entry> <threads> <output> <resource>...
//     dispatches one group of `threads` by 1 by 1; the output is what each written resource holds after it, in order.
//     A resource is one of, those of a kind in the order of their slots:
//       read <file>                                      a read-only storage buffer
//       write <bytes>                                    a read-write storage buffer, zeroed
//       uniform <file>                                   a uniform buffer
//       sampled <rgba32|r32> <width> <height> <depth> <file>   a texture with a linear sampler clamped to its edge, a
//                                                        volume where the depth is above 1
//       image <width> <height> <file>                    a read-write texture of `r32_float`, read as well as written
//   run draw <vertex module> <entry> <fragment module> <entry> <side> <picture> <output> <attribute|index>
//     draws a square over the whole target, `side` texels wide as the picture is, its corners a vertex attribute or
//     what the vertex entry makes of its index, a `picture` of `-` for a fragment entry without a texture; the output
//     is the target's RGBA bytes
//   run create <vertex|fragment|compute> <module> <entry> <output> <samplers> <storage textures> <storage buffers>
//              <uniform buffers> <read-write textures> <read-write buffers> <x> <y> <z>
//     creates the shader, or the compute pipeline, from what `gpu.shader_info` says of it; the output is one byte
//   run limits <output>
//     the output is one `u32`, the device's `subTexelPrecisionBits`

#include <SDL3/SDL.h>
#include <SDL3/SDL_vulkan.h>
#include <stdlib.h>
#include <string.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan_core.h>

[[noreturn]] static void fail(const char *step) {
    SDL_Log("%s: %s", step, SDL_GetError());
    exit(1);
}

static void *need(void *made, const char *step) {
    if (made == NULL) fail(step);
    return made;
}

static SDL_GPUTransferBuffer *transfer_new(SDL_GPUDevice *device, SDL_GPUTransferBufferUsage usage, const void *bytes,
                                           Uint32 size) {
    SDL_GPUTransferBufferCreateInfo info = {.usage = usage, .size = size};
    SDL_GPUTransferBuffer *transfer = need(SDL_CreateGPUTransferBuffer(device, &info), "transfer buffer");
    if (bytes != NULL) {
        memcpy(need(SDL_MapGPUTransferBuffer(device, transfer, false), "map"), bytes, size);
        SDL_UnmapGPUTransferBuffer(device, transfer);
    }
    return transfer;
}

static SDL_GPUBuffer *buffer_new(SDL_GPUDevice *device, SDL_GPUCopyPass *pass, SDL_GPUBufferUsageFlags usage,
                                 const void *bytes, Uint32 size) {
    SDL_GPUBufferCreateInfo info = {.usage = usage, .size = size};
    SDL_GPUBuffer *buffer = need(SDL_CreateGPUBuffer(device, &info), "buffer");
    SDL_GPUTransferBuffer *transfer = transfer_new(device, SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD, bytes, size);
    SDL_UploadToGPUBuffer(pass, &(SDL_GPUTransferBufferLocation){.transfer_buffer = transfer},
                          &(SDL_GPUBufferRegion){.buffer = buffer, .size = size}, false);
    SDL_ReleaseGPUTransferBuffer(device, transfer);
    return buffer;
}

/// Waits for the commands and writes what they left in `transfer`.
static void finish(SDL_GPUDevice *device, SDL_GPUCommandBuffer *commands, SDL_GPUTransferBuffer *transfer, Uint32 size,
                   const char *output) {
    SDL_GPUFence *fence = need(SDL_SubmitGPUCommandBufferAndAcquireFence(commands), "submit");
    if (!SDL_WaitForGPUFences(device, true, &fence, 1)) fail("wait");
    SDL_ReleaseGPUFence(device, fence);
    void *bytes = need(SDL_MapGPUTransferBuffer(device, transfer, false), "map");
    if (!SDL_SaveFile(output, bytes, size)) fail("output");
    SDL_UnmapGPUTransferBuffer(device, transfer);
    SDL_ReleaseGPUTransferBuffer(device, transfer);
}

enum { SLOTS_MAX = 8 };

/// A texture filled with the file's texels.
static SDL_GPUTexture *texture_new(SDL_GPUDevice *device, SDL_GPUCopyPass *pass, SDL_GPUTextureCreateInfo info,
                                   Uint32 texel_size, const char *path) {
    info.type = info.layer_count_or_depth > 1 ? SDL_GPU_TEXTURETYPE_3D : SDL_GPU_TEXTURETYPE_2D;
    info.num_levels = 1;
    size_t size;
    void *texels = need(SDL_LoadFile(path, &size), "texels");
    if (size != (size_t)texel_size * info.width * info.height * info.layer_count_or_depth) fail("texel count");
    SDL_GPUTexture *texture = need(SDL_CreateGPUTexture(device, &info), "texture");
    SDL_GPUTransferBuffer *upload = transfer_new(device, SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD, texels, (Uint32)size);
    SDL_GPUTextureRegion whole = {
        .texture = texture, .w = info.width, .h = info.height, .d = info.layer_count_or_depth};
    SDL_UploadToGPUTexture(pass, &(SDL_GPUTextureTransferInfo){.transfer_buffer = upload}, &whole, false);
    SDL_ReleaseGPUTransferBuffer(device, upload);
    SDL_free(texels);
    return texture;
}

static void compute(SDL_GPUDevice *device, int count, char **arguments) {
    SDL_GPUBuffer *read[SLOTS_MAX];
    SDL_GPUStorageBufferReadWriteBinding written[SLOTS_MAX] = {0};
    Uint32 written_sizes[SLOTS_MAX];
    SDL_GPUTextureSamplerBinding sampled[SLOTS_MAX] = {0};
    SDL_GPUStorageTextureReadWriteBinding images[SLOTS_MAX] = {0};
    SDL_GPUTextureCreateInfo image_infos[SLOTS_MAX];
    Uint32 read_count = 0, written_count = 0, uniform_count = 0, sampled_count = 0, image_count = 0, output_size = 0;

    SDL_GPUSamplerCreateInfo linear = {
        .min_filter = SDL_GPU_FILTER_LINEAR,
        .mag_filter = SDL_GPU_FILTER_LINEAR,
        .address_mode_u = SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE,
        .address_mode_v = SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE,
        .address_mode_w = SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE,
    };
    SDL_GPUSampler *sampler = need(SDL_CreateGPUSampler(device, &linear), "sampler");
    SDL_GPUCommandBuffer *commands = need(SDL_AcquireGPUCommandBuffer(device), "commands");
    SDL_GPUCopyPass *copy = SDL_BeginGPUCopyPass(commands);
    for (int at = 4; at < count;) {
        const char *kind = arguments[at];
        char **words = arguments + at + 1;
        int left = count - at - 1;
        if (read_count == SLOTS_MAX || written_count == SLOTS_MAX || sampled_count == SLOTS_MAX ||
            image_count == SLOTS_MAX) {
            fail("resource count");
        }
        if (strcmp(kind, "read") == 0 && left >= 1) {
            size_t size;
            void *bytes = need(SDL_LoadFile(words[0], &size), "buffer file");
            read[read_count] =
                buffer_new(device, copy, SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_READ, bytes, (Uint32)size);
            read_count += 1;
            SDL_free(bytes);
            at += 2;
        } else if (strcmp(kind, "write") == 0 && left >= 1) {
            Uint32 size = (Uint32)atoi(words[0]);
            void *zeros = need(SDL_calloc(1, size), "zeros");
            written[written_count].buffer =
                buffer_new(device, copy, SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_WRITE, zeros, size);
            written_sizes[written_count] = size;
            written_count += 1;
            output_size += size;
            SDL_free(zeros);
            at += 2;
        } else if (strcmp(kind, "uniform") == 0 && left >= 1) {
            size_t size;
            void *bytes = need(SDL_LoadFile(words[0], &size), "uniform file");
            SDL_PushGPUComputeUniformData(commands, uniform_count, bytes, (Uint32)size);
            uniform_count += 1;
            SDL_free(bytes);
            at += 2;
        } else if (strcmp(kind, "sampled") == 0 && left >= 5) {
            bool is_wide = strcmp(words[0], "rgba32") == 0;
            SDL_GPUTextureCreateInfo info = {
                .format = is_wide ? SDL_GPU_TEXTUREFORMAT_R32G32B32A32_FLOAT : SDL_GPU_TEXTUREFORMAT_R32_FLOAT,
                .usage = SDL_GPU_TEXTUREUSAGE_SAMPLER,
                .width = (Uint32)atoi(words[1]),
                .height = (Uint32)atoi(words[2]),
                .layer_count_or_depth = (Uint32)atoi(words[3]),
            };
            sampled[sampled_count].texture = texture_new(device, copy, info, is_wide ? 16 : 4, words[4]);
            sampled[sampled_count].sampler = sampler;
            sampled_count += 1;
            at += 6;
        } else if (strcmp(kind, "image") == 0 && left >= 3) {
            SDL_GPUTextureCreateInfo info = {
                .format = SDL_GPU_TEXTUREFORMAT_R32_FLOAT,
                .usage = SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE,
                .width = (Uint32)atoi(words[0]),
                .height = (Uint32)atoi(words[1]),
                .layer_count_or_depth = 1,
            };
            images[image_count].texture = texture_new(device, copy, info, 4, words[2]);
            image_infos[image_count] = info;
            image_count += 1;
            output_size += 4 * info.width * info.height;
            at += 4;
        } else {
            fail("a resource's words");
        }
    }
    SDL_EndGPUCopyPass(copy);

    size_t code_size;
    void *code = need(SDL_LoadFile(arguments[0], &code_size), "module");
    SDL_GPUComputePipelineCreateInfo info = {
        .code_size = code_size,
        .code = code,
        .entrypoint = arguments[1],
        .format = SDL_GPU_SHADERFORMAT_SPIRV,
        .num_samplers = sampled_count,
        .num_readonly_storage_buffers = read_count,
        .num_readwrite_storage_textures = image_count,
        .num_readwrite_storage_buffers = written_count,
        .num_uniform_buffers = uniform_count,
        .threadcount_x = (Uint32)atoi(arguments[2]),
        .threadcount_y = 1,
        .threadcount_z = 1,
    };
    SDL_GPUComputePipeline *pipeline = need(SDL_CreateGPUComputePipeline(device, &info), "compute pipeline");
    SDL_free(code);

    SDL_GPUComputePass *pass = SDL_BeginGPUComputePass(commands, images, image_count, written, written_count);
    SDL_BindGPUComputePipeline(pass, pipeline);
    if (sampled_count > 0) SDL_BindGPUComputeSamplers(pass, 0, sampled, sampled_count);
    if (read_count > 0) SDL_BindGPUComputeStorageBuffers(pass, 0, read, read_count);
    SDL_DispatchGPUCompute(pass, 1, 1, 1);
    SDL_EndGPUComputePass(pass);

    SDL_GPUTransferBuffer *transfer = transfer_new(device, SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD, NULL, output_size);
    copy = SDL_BeginGPUCopyPass(commands);
    Uint32 offset = 0;
    for (Uint32 index = 0; index < written_count; index += 1) {
        SDL_GPUBufferRegion region = {.buffer = written[index].buffer, .size = written_sizes[index]};
        SDL_DownloadFromGPUBuffer(copy, &region,
                                  &(SDL_GPUTransferBufferLocation){.transfer_buffer = transfer, .offset = offset});
        offset += written_sizes[index];
    }
    for (Uint32 index = 0; index < image_count; index += 1) {
        Uint32 width = image_infos[index].width, height = image_infos[index].height;
        SDL_GPUTextureRegion region = {.texture = images[index].texture, .w = width, .h = height, .d = 1};
        SDL_DownloadFromGPUTexture(copy, &region,
                                   &(SDL_GPUTextureTransferInfo){.transfer_buffer = transfer, .offset = offset});
        offset += 4 * width * height;
    }
    SDL_EndGPUCopyPass(copy);
    finish(device, commands, transfer, output_size, arguments[3]);
    for (Uint32 index = 0; index < read_count; index += 1) SDL_ReleaseGPUBuffer(device, read[index]);
    for (Uint32 index = 0; index < written_count; index += 1) SDL_ReleaseGPUBuffer(device, written[index].buffer);
    for (Uint32 index = 0; index < sampled_count; index += 1) SDL_ReleaseGPUTexture(device, sampled[index].texture);
    for (Uint32 index = 0; index < image_count; index += 1) SDL_ReleaseGPUTexture(device, images[index].texture);
    SDL_ReleaseGPUSampler(device, sampler);
    SDL_ReleaseGPUComputePipeline(device, pipeline);
}

static SDL_GPUShader *shader_new(SDL_GPUDevice *device, char **arguments, SDL_GPUShaderStage stage,
                                 Uint32 sampler_count) {
    size_t code_size;
    void *code = need(SDL_LoadFile(arguments[0], &code_size), "module");
    SDL_GPUShaderCreateInfo info = {
        .code_size = code_size,
        .code = code,
        .entrypoint = arguments[1],
        .format = SDL_GPU_SHADERFORMAT_SPIRV,
        .stage = stage,
        .num_samplers = sampler_count,
    };
    SDL_GPUShader *shader = need(SDL_CreateGPUShader(device, &info), "shader");
    SDL_free(code);
    return shader;
}

static void draw(SDL_GPUDevice *device, char **arguments) {
    Uint32 side = (Uint32)atoi(arguments[4]), bytes = 4 * side * side;
    bool has_picture = strcmp(arguments[5], "-") != 0, has_attribute = strcmp(arguments[7], "attribute") == 0;
    SDL_GPUTextureFormat format = SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM;
    SDL_GPUShader *vertex = shader_new(device, arguments, SDL_GPU_SHADERSTAGE_VERTEX, 0);
    SDL_GPUShader *fragment = shader_new(device, arguments + 2, SDL_GPU_SHADERSTAGE_FRAGMENT, has_picture);
    SDL_GPUVertexBufferDescription corner = {.pitch = 2 * sizeof(float)};
    SDL_GPUVertexAttribute position = {.format = SDL_GPU_VERTEXELEMENTFORMAT_FLOAT2};
    SDL_GPUColorTargetDescription color = {.format = format};
    SDL_GPUGraphicsPipelineCreateInfo info = {
        .vertex_shader = vertex,
        .fragment_shader = fragment,
        .primitive_type = SDL_GPU_PRIMITIVETYPE_TRIANGLESTRIP,
        .vertex_input_state = {&corner, has_attribute, &position, has_attribute},
        .target_info = {.color_target_descriptions = &color, .num_color_targets = 1},
    };
    SDL_GPUGraphicsPipeline *pipeline = need(SDL_CreateGPUGraphicsPipeline(device, &info), "graphics pipeline");
    SDL_ReleaseGPUShader(device, vertex);
    SDL_ReleaseGPUShader(device, fragment);
    SDL_GPUSampler *sampler = need(SDL_CreateGPUSampler(device, &(SDL_GPUSamplerCreateInfo){0}), "sampler");
    SDL_GPUTextureCreateInfo texture_info = {
        .format = format,
        .usage = SDL_GPU_TEXTUREUSAGE_COLOR_TARGET,
        .width = side,
        .height = side,
        .layer_count_or_depth = 1,
        .num_levels = 1,
    };
    SDL_GPUTexture *target = need(SDL_CreateGPUTexture(device, &texture_info), "target");
    texture_info.usage = SDL_GPU_TEXTUREUSAGE_SAMPLER;

    const float corners[] = {-1, -1, 1, -1, -1, 1, 1, 1};
    SDL_GPUCommandBuffer *commands = need(SDL_AcquireGPUCommandBuffer(device), "commands");
    SDL_GPUCopyPass *copy = SDL_BeginGPUCopyPass(commands);
    SDL_GPUBuffer *square = buffer_new(device, copy, SDL_GPU_BUFFERUSAGE_VERTEX, corners, sizeof corners);
    SDL_GPUTexture *texture = has_picture ? texture_new(device, copy, texture_info, 4, arguments[5]) : NULL;
    SDL_EndGPUCopyPass(copy);

    SDL_GPUColorTargetInfo cleared = {.texture = target, .load_op = SDL_GPU_LOADOP_CLEAR};
    SDL_GPURenderPass *pass = SDL_BeginGPURenderPass(commands, &cleared, 1, NULL);
    SDL_BindGPUGraphicsPipeline(pass, pipeline);
    if (has_attribute) SDL_BindGPUVertexBuffers(pass, 0, &(SDL_GPUBufferBinding){.buffer = square}, 1);
    SDL_GPUTextureSamplerBinding picture = {.texture = texture, .sampler = sampler};
    if (has_picture) SDL_BindGPUFragmentSamplers(pass, 0, &picture, 1);
    SDL_DrawGPUPrimitives(pass, 4, 1, 0, 0);
    SDL_EndGPURenderPass(pass);

    SDL_GPUTransferBuffer *transfer = transfer_new(device, SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD, NULL, bytes);
    copy = SDL_BeginGPUCopyPass(commands);
    SDL_DownloadFromGPUTexture(copy, &(SDL_GPUTextureRegion){.texture = target, .w = side, .h = side, .d = 1},
                               &(SDL_GPUTextureTransferInfo){.transfer_buffer = transfer});
    SDL_EndGPUCopyPass(copy);
    finish(device, commands, transfer, bytes, arguments[6]);
    SDL_ReleaseGPUBuffer(device, square);
    if (has_picture) SDL_ReleaseGPUTexture(device, texture);
    SDL_ReleaseGPUTexture(device, target);
    SDL_ReleaseGPUSampler(device, sampler);
    SDL_ReleaseGPUGraphicsPipeline(device, pipeline);
}

static void create(SDL_GPUDevice *device, char **arguments) {
    size_t code_size;
    void *code = need(SDL_LoadFile(arguments[1], &code_size), "module");
    Uint32 counts[9];
    for (int index = 0; index < 9; index += 1) counts[index] = (Uint32)atoi(arguments[4 + index]);
    if (strcmp(arguments[0], "compute") == 0) {
        SDL_GPUComputePipelineCreateInfo info = {
            .code_size = code_size,
            .code = code,
            .entrypoint = arguments[2],
            .format = SDL_GPU_SHADERFORMAT_SPIRV,
            .num_samplers = counts[0],
            .num_readonly_storage_textures = counts[1],
            .num_readonly_storage_buffers = counts[2],
            .num_uniform_buffers = counts[3],
            .num_readwrite_storage_textures = counts[4],
            .num_readwrite_storage_buffers = counts[5],
            .threadcount_x = counts[6],
            .threadcount_y = counts[7],
            .threadcount_z = counts[8],
        };
        SDL_ReleaseGPUComputePipeline(device, need(SDL_CreateGPUComputePipeline(device, &info), "compute pipeline"));
    } else {
        bool is_vertex = strcmp(arguments[0], "vertex") == 0;
        SDL_GPUShaderCreateInfo info = {
            .code_size = code_size,
            .code = code,
            .entrypoint = arguments[2],
            .format = SDL_GPU_SHADERFORMAT_SPIRV,
            .stage = is_vertex ? SDL_GPU_SHADERSTAGE_VERTEX : SDL_GPU_SHADERSTAGE_FRAGMENT,
            .num_samplers = counts[0],
            .num_storage_textures = counts[1],
            .num_storage_buffers = counts[2],
            .num_uniform_buffers = counts[3],
        };
        SDL_ReleaseGPUShader(device, need(SDL_CreateGPUShader(device, &info), "shader"));
    }
    SDL_free(code);
    if (!SDL_SaveFile(arguments[3], "1", 1)) fail("output");
}

/// SDL's GPU API tells no limit, so this asks Vulkan for the device of the name SDL gives.
static void limits(SDL_GPUDevice *device, const char *output) {
    const char *name =
        SDL_GetStringProperty(SDL_GetGPUDeviceProperties(device), SDL_PROP_GPU_DEVICE_NAME_STRING, "");
    PFN_vkGetInstanceProcAddr function_find = (PFN_vkGetInstanceProcAddr)SDL_Vulkan_GetVkGetInstanceProcAddr();
    if (function_find == NULL) fail("vkGetInstanceProcAddr");
    PFN_vkCreateInstance instance_create = (PFN_vkCreateInstance)function_find(NULL, "vkCreateInstance");
    VkInstanceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    VkInstance instance;
    if (instance_create(&info, NULL, &instance) != VK_SUCCESS) fail("instance");
    PFN_vkEnumeratePhysicalDevices devices_list =
        (PFN_vkEnumeratePhysicalDevices)function_find(instance, "vkEnumeratePhysicalDevices");
    PFN_vkGetPhysicalDeviceProperties properties_get =
        (PFN_vkGetPhysicalDeviceProperties)function_find(instance, "vkGetPhysicalDeviceProperties");
    PFN_vkDestroyInstance instance_destroy =
        (PFN_vkDestroyInstance)function_find(instance, "vkDestroyInstance");
    VkPhysicalDevice devices[SLOTS_MAX];
    Uint32 device_count = SLOTS_MAX, bits = 0;
    if (devices_list(instance, &device_count, devices) != VK_SUCCESS) fail("devices");
    for (Uint32 index = 0; index < device_count; index += 1) {
        VkPhysicalDeviceProperties properties;
        properties_get(devices[index], &properties);
        if (strcmp(properties.deviceName, name) == 0) bits = properties.limits.subTexelPrecisionBits;
    }
    instance_destroy(instance, NULL);
    if (bits == 0) fail("the device's limits");
    if (!SDL_SaveFile(output, &bits, sizeof bits)) fail("output");
}

int main(int count, char **arguments) {
    // Never a window or the desktop's display, whatever the environment says.
    SDL_SetHintWithPriority(SDL_HINT_VIDEO_DRIVER, "offscreen", SDL_HINT_OVERRIDE);
    if (!SDL_Init(SDL_INIT_VIDEO)) fail("init");
    SDL_GPUDevice *device = need(SDL_CreateGPUDevice(SDL_GPU_SHADERFORMAT_SPIRV, true, "vulkan"), "device");
    if (count >= 6 && strcmp(arguments[1], "compute") == 0) {
        compute(device, count - 2, arguments + 2);
    } else if (count == 10 && strcmp(arguments[1], "draw") == 0) {
        draw(device, arguments + 2);
    } else if (count == 15 && strcmp(arguments[1], "create") == 0) {
        create(device, arguments + 2);
    } else if (count == 3 && strcmp(arguments[1], "limits") == 0) {
        limits(device, arguments[2]);
    } else {
        fail("usage");
    }
    SDL_DestroyGPUDevice(device);
    SDL_Quit();
    return 0;
}
