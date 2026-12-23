//! The Vulkan renderer: one pipeline, swapchains whose images keep their content between frames,
//! scissored redraws of the damaged rectangles only, and presents that tell the compositor what
//! changed (`VK_KHR_incremental_present`, which Mesa turns into `wl_surface.damage_buffer`).
//!
//! `Gpu` holds what every surface shares: the device, the pipeline, the glyph atlas. A `Target` is
//! one surface's swapchain (the window's, or a layer's), with its own frames in flight and the
//! damage history of its images.

use std::ffi::{CStr, c_void};
use std::io::Cursor;

use ash::vk;

use crate::geom::Rect;
use crate::text::{ATLAS_SIZE, Atlas};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const FRAMES_IN_FLIGHT: usize = 2;

/// One quad as the shader takes it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Instance {
    pub rect: [f32; 4],
    pub color: [f32; 4],
    pub uv: [f32; 4],
    pub params: [f32; 4],
    /// What of it may be drawn (a scroll area's box): the quad is shrunk to it, so clipped
    /// pixels are never shaded.
    pub clip: [f32; 4],
}

/// No clip.
pub const UNCLIPPED: [f32; 4] = [-1.0e9, -1.0e9, 1.0e9, 1.0e9];

impl Instance {
    pub fn quad(rect: Rect, color: [f32; 4], radius: f32, border: f32) -> Instance {
        Instance { rect: rect_f(rect), color, uv: [0.0; 4], params: [radius, border, 0.0, 0.0], clip: UNCLIPPED }
    }

    /// A rounded rectangle with a radius per corner: top-left, top-right, bottom-right,
    /// bottom-left (physical pixels).
    pub fn quad_corners(rect: Rect, color: [f32; 4], radii: [f32; 4], border: f32) -> Instance {
        Instance { rect: rect_f(rect), color, uv: radii, params: [0.0, border, 0.0, 1.0], clip: UNCLIPPED }
    }

    /// A picture: `rect` (device pixels, fractions allowed) shows the part `uv` (0 to 1) of the
    /// texture in `slot`, its corners rounded by `radius`.
    pub fn image(rect: [f32; 4], uv: [f32; 4], slot: u32, radius: f32) -> Instance {
        Instance { rect, color: [1.0, 1.0, 1.0, 1.0], uv, params: [radius, slot as f32, 4.0, 0.0], clip: UNCLIPPED }
    }

    /// A rounded rectangle filled from `top` at its top to `bottom` at its bottom.
    pub fn gradient(rect: Rect, top: [f32; 4], bottom: [f32; 4], radius: f32) -> Instance {
        Instance { rect: rect_f(rect), color: top, uv: bottom, params: [radius, 0.0, 5.0, 0.0], clip: UNCLIPPED }
    }

    /// Its kind, as the shader reads it (0 rect, 1 glyph, 2 shadow, 3 segment, 4 image, 5
    /// gradient).
    fn kind(&self) -> u32 {
        self.params[2].round() as u32
    }

    /// A gradient: its bottom colour is in `uv`, faded with it.
    pub fn is_gradient(&self) -> bool {
        self.kind() == 5
    }

    /// The texture a picture samples.
    pub fn image_slot(&self) -> Option<u32> {
        (self.kind() == 4).then(|| self.params[1] as u32)
    }

    pub fn glyph(rect: Rect, uv: Rect, color: [f32; 4]) -> Instance {
        Instance { rect: rect_f(rect), color, uv: rect_f(uv), params: [0.0, 0.0, 1.0, 0.0], clip: UNCLIPPED }
    }

    /// A rounded rectangle `shape` blurred by a Gaussian of `sigma` (physical pixels): the quad
    /// reaches three sigmas past it, where the blur has faded out.
    pub fn shadow(shape: Rect, radius: f32, sigma: f32, color: [f32; 4]) -> Instance {
        let reach = (3.0 * sigma).ceil() as i32;
        Instance { rect: rect_f(shape.outset(reach)), color, uv: rect_f(shape), params: [radius, sigma, 2.0, 0.0], clip: UNCLIPPED }
    }

    /// A line from `a` to `b` (physical pixels), `width` wide with round caps: the quad covers
    /// its ends and caps, and a pixel more for its edge.
    pub fn segment(a: (f32, f32), b: (f32, f32), width: f32, color: [f32; 4]) -> Instance {
        let reach = width / 2.0 + 1.0;
        let rect = [(a.0.min(b.0) - reach).floor(), (a.1.min(b.1) - reach).floor(), (a.0.max(b.0) + reach).ceil(), (a.1.max(b.1) + reach).ceil()];
        Instance { rect, color, uv: [a.0, a.1, b.0, b.1], params: [width / 2.0, 0.0, 3.0, 0.0], clip: UNCLIPPED }
    }

    /// A glyph turned by `radians` (clockwise) about its centre, within its own quad.
    pub fn rotated(mut self, radians: f32) -> Instance {
        self.params[3] = radians;
        self
    }

    pub fn clipped(mut self, clip: Rect) -> Instance {
        self.clip = rect_f(clip);
        self
    }

    pub fn offset(self, dx: i32, dy: i32) -> Instance {
        self.offset_f(dx as f32, dy as f32)
    }

    /// Moved by fractions of a pixel.
    pub fn offset_f(mut self, dx: f32, dy: f32) -> Instance {
        self.rect[0] += dx;
        self.rect[1] += dy;
        self.rect[2] += dx;
        self.rect[3] += dy;
        // A shadow's shape and a segment's ends are places too.
        if matches!(self.kind(), 2 | 3) {
            self.uv[0] += dx;
            self.uv[1] += dy;
            self.uv[2] += dx;
            self.uv[3] += dy;
        }
        self
    }

    /// Scaled by `k` about the origin: its rectangle, corners and border (a shadow's shape and
    /// blur too). A glyph is sampled stretched.
    pub fn scaled(mut self, k: f32) -> Instance {
        for v in &mut self.rect {
            *v *= k;
        }
        match self.kind() {
            2 | 3 => {
                for v in &mut self.uv {
                    *v *= k;
                }
                self.params[0] *= k;
                self.params[1] *= k;
            }
            0 => {
                self.params[0] *= k;
                self.params[1] *= k;
            }
            // A picture's and a gradient's radius; a picture's slot stays.
            4 | 5 => self.params[0] *= k,
            _ => {}
        }
        self
    }

    /// The pixels it can touch: its rectangle within its clip.
    pub fn bounds(&self) -> Rect {
        let r = Rect { x0: self.rect[0].floor() as i32, y0: self.rect[1].floor() as i32, x1: self.rect[2].ceil() as i32, y1: self.rect[3].ceil() as i32 };
        if self.clip == UNCLIPPED {
            return r;
        }
        let c = Rect { x0: self.clip[0].floor() as i32, y0: self.clip[1].floor() as i32, x1: self.clip[2].ceil() as i32, y1: self.clip[3].ceil() as i32 };
        r.intersect(&c)
    }
}

fn rect_f(r: Rect) -> [f32; 4] {
    [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32]
}

/// A scissor and the instances under it.
pub struct Batch {
    pub scissor: Rect,
    pub instances: Vec<Instance>,
}

/// What a frame asks of the renderer.
pub struct FrameDraw<'a> {
    pub image: u32,
    /// Draw the whole image (its content is unknown); otherwise clear and redraw only the
    /// batches' scissors over the kept content.
    pub full: bool,
    pub batches: &'a [Batch],
    pub background: [f32; 4],
    /// What changed since the frame presented before, for the compositor; `None`: everything.
    pub present_damage: Option<&'a [Rect]>,
    /// Pictures' textures to free and to make before drawing.
    pub textures: &'a crate::images::TextureWork,
}

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    ptr: *mut c_void,
    size: u64,
}

struct FrameRes {
    pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    instances: Option<Buffer>,
    /// The pictures' pixels this frame uploaded: freed once it is done.
    staging: Vec<Buffer>,
}

/// A picture's texture: its image with its smaller copies, and the descriptor set that samples
/// it (with the glyph atlas, so glyphs draw in the same run).
struct Texture {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    set: vk::DescriptorSet,
}

/// The largest side a picture's texture has: larger ones are halved until they fit.
const MAX_TEXTURE: u32 = 8192;
/// How many pictures can have a texture at once.
const MAX_TEXTURES: u32 = 1024;

/// What every surface shares.
pub struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    surface_fn: ash::khr::surface::Instance,
    wl_fn: ash::khr::wayland_surface::Instance,
    display: *mut c_void,
    pdev: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_family: u32,
    swapchain_fn: ash::khr::swapchain::Device,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    pub incremental_present: bool,
    pub device_name: String,
    format: vk::Format,

    set_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    sampler: vk::Sampler,
    atlas: vk::Image,
    atlas_memory: vk::DeviceMemory,
    atlas_view: vk::ImageView,
    atlas_ready: bool,
    /// Atlas uploads: their own submission, before any target draws with the new glyphs.
    upload_pool: vk::CommandPool,
    upload_cmd: vk::CommandBuffer,
    upload_fence: vk::Fence,
    staging: Option<Buffer>,
    /// The pictures' textures, by slot (`images::ImageCache` hands the slots out).
    textures: std::cell::RefCell<Vec<Option<Texture>>>,
    texture_pool: vk::DescriptorPool,
    /// Trilinear, for pictures drawn at any size.
    image_sampler: vk::Sampler,
}

/// One surface's swapchain.
pub struct Target {
    surface: vk::SurfaceKHR,
    /// A layer's buffer is see-through where nothing is drawn; the window's is opaque.
    transparent: bool,
    swapchain: vk::SwapchainKHR,
    extent: vk::Extent2D,
    present_mode: vk::PresentModeKHR,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    render_done: Vec<vk::Semaphore>,
    frames: Vec<FrameRes>,
    frame: usize,
}

impl Gpu {
    /// The GPU, and the target of the window's surface.
    ///
    /// # Safety
    /// `display` and `surface` must be a live `wl_display` and `wl_surface` that outlive them.
    pub unsafe fn new(display: *mut c_void, surface: *mut c_void) -> Result<(Gpu, Target)> {
        unsafe {
            let entry = ash::Entry::load()?;
            let app = vk::ApplicationInfo::default().application_name(c"zax").api_version(vk::API_VERSION_1_3);
            let exts = [ash::khr::surface::NAME.as_ptr(), ash::khr::wayland_surface::NAME.as_ptr()];
            let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&exts), None)?;
            let surface_fn = ash::khr::surface::Instance::new(&entry, &instance);
            let wl_fn = ash::khr::wayland_surface::Instance::new(&entry, &instance);
            let main = wl_fn.create_wayland_surface(&vk::WaylandSurfaceCreateInfoKHR::default().display(display.cast()).surface(surface.cast()), None)?;

            // The first GPU (not a CPU rasterizer) that can present to the surface.
            let mut chosen = None;
            for pdev in instance.enumerate_physical_devices()? {
                let props = instance.get_physical_device_properties(pdev);
                if props.api_version < vk::API_VERSION_1_3 {
                    continue;
                }
                let families = instance.get_physical_device_queue_family_properties(pdev);
                let Some(qf) = families.iter().enumerate().position(|(i, f)| {
                    f.queue_flags.contains(vk::QueueFlags::GRAPHICS) && surface_fn.get_physical_device_surface_support(pdev, i as u32, main).unwrap_or(false)
                }) else {
                    continue;
                };
                let cpu = props.device_type == vk::PhysicalDeviceType::CPU;
                if chosen.as_ref().is_none_or(|&(_, _, was_cpu)| was_cpu && !cpu) {
                    chosen = Some((pdev, qf as u32, cpu));
                }
            }
            let (pdev, queue_family, _) = chosen.ok_or("no Vulkan 1.3 device can present to this Wayland surface")?;
            let props = instance.get_physical_device_properties(pdev);
            let device_name = props.device_name_as_c_str().unwrap_or(c"?").to_string_lossy().into_owned();

            let available = instance.enumerate_device_extension_properties(pdev)?;
            let has = |name: &CStr| available.iter().any(|e| e.extension_name_as_c_str() == Ok(name));
            let incremental_present = has(ash::khr::incremental_present::NAME) && std::env::var_os("ZAX_NO_INCREMENTAL").is_none();
            let mut dev_exts = vec![ash::khr::swapchain::NAME.as_ptr()];
            if incremental_present {
                dev_exts.push(ash::khr::incremental_present::NAME.as_ptr());
            }
            let priorities = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(queue_family).queue_priorities(&priorities)];
            let mut f13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
            let device = instance.create_device(pdev, &vk::DeviceCreateInfo::default().queue_create_infos(&queues).enabled_extension_names(&dev_exts).push_next(&mut f13), None)?;
            let queue = device.get_device_queue(queue_family, 0);
            let swapchain_fn = ash::khr::swapchain::Device::new(&instance, &device);
            let mem_props = instance.get_physical_device_memory_properties(pdev);

            let formats = surface_fn.get_physical_device_surface_formats(pdev, main)?;
            let format = [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
                .into_iter()
                .find(|f| formats.iter().any(|s| s.format == *f))
                .unwrap_or(formats[0].format);

            let upload_pool = device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(queue_family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None)?;
            let upload_cmd = device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(upload_pool).command_buffer_count(1))?[0];
            let upload_fence = device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None)?;
            let mut gpu = Gpu {
                _entry: entry,
                instance,
                surface_fn,
                wl_fn,
                display,
                pdev,
                device,
                queue,
                queue_family,
                swapchain_fn,
                mem_props,
                incremental_present,
                device_name,
                format,
                set_layout: vk::DescriptorSetLayout::null(),
                pool: vk::DescriptorPool::null(),
                set: vk::DescriptorSet::null(),
                layout: vk::PipelineLayout::null(),
                pipeline: vk::Pipeline::null(),
                sampler: vk::Sampler::null(),
                atlas: vk::Image::null(),
                atlas_memory: vk::DeviceMemory::null(),
                atlas_view: vk::ImageView::null(),
                atlas_ready: false,
                upload_pool,
                upload_cmd,
                upload_fence,
                staging: None,
                textures: std::cell::RefCell::new(Vec::new()),
                texture_pool: vk::DescriptorPool::null(),
                image_sampler: vk::Sampler::null(),
            };
            gpu.create_pipeline()?;
            gpu.create_atlas()?;
            let target = gpu.target_for(main, false)?;
            Ok((gpu, target))
        }
    }

    /// A target for another surface of the same display: a layer's, see-through.
    ///
    /// # Safety
    /// `surface` must be a live `wl_surface` that outlives the target.
    pub unsafe fn layer_target(&self, surface: *mut c_void) -> Result<Target> {
        unsafe {
            let vk_surface = self.wl_fn.create_wayland_surface(&vk::WaylandSurfaceCreateInfoKHR::default().display(self.display.cast()).surface(surface.cast()), None)?;
            if !self.surface_fn.get_physical_device_surface_support(self.pdev, self.queue_family, vk_surface)? {
                self.surface_fn.destroy_surface(vk_surface, None);
                return Err("the GPU can't present to a layer's surface".into());
            }
            self.target_for(vk_surface, true)
        }
    }

    unsafe fn target_for(&self, surface: vk::SurfaceKHR, transparent: bool) -> Result<Target> {
        unsafe {
            let mut frames = Vec::new();
            for _ in 0..FRAMES_IN_FLIGHT {
                let pool = self.device.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(self.queue_family).flags(vk::CommandPoolCreateFlags::TRANSIENT), None)?;
                let cmd = self.device.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))?[0];
                let fence = self.device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None)?;
                let acquired = self.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
                frames.push(FrameRes { pool, cmd, fence, acquired, instances: None, staging: Vec::new() });
            }
            Ok(Target {
                surface,
                transparent,
                swapchain: vk::SwapchainKHR::null(),
                extent: vk::Extent2D::default(),
                present_mode: vk::PresentModeKHR::FIFO,
                images: Vec::new(),
                views: Vec::new(),
                render_done: Vec::new(),
                frames,
                frame: 0,
            })
        }
    }

    /// Sends the atlas's new glyphs to the GPU, in a submission of their own: queued before the
    /// targets' draws, whose sampling the upload's barrier orders after it.
    pub fn upload_atlas(&mut self, atlas: &mut Atlas) -> Result<()> {
        unsafe {
            let dirty = atlas.take_dirty();
            if dirty.is_empty() && self.atlas_ready {
                return Ok(());
            }
            let device = self.device.clone();
            device.wait_for_fences(&[self.upload_fence], true, u64::MAX)?;
            device.reset_fences(&[self.upload_fence])?;
            let cmd = self.upload_cmd;
            device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let range = color_range();
            let from = if self.atlas_ready { vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL } else { vk::ImageLayout::UNDEFINED };
            if dirty.is_empty() {
                // Nothing to copy yet, but the shader must see a readable image.
                let b = vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::NONE)
                    .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                    .old_layout(from)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .image(self.atlas)
                    .subresource_range(range);
                device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&b)));
            } else {
                let (w, h) = (dirty.width() as u32, dirty.height() as u32);
                let bytes = (w * h) as u64;
                if self.staging.as_ref().is_none_or(|b| b.size < bytes) {
                    if let Some(old) = self.staging.take() {
                        self.free_buffer(old);
                    }
                    self.staging = Some(self.host_buffer(bytes.next_power_of_two().max(64 * 1024), vk::BufferUsageFlags::TRANSFER_SRC)?);
                }
                let staging = self.staging.as_ref().unwrap();
                let dst = staging.ptr as *mut u8;
                for row in 0..h {
                    let src = ((dirty.y0 as u32 + row) * ATLAS_SIZE + dirty.x0 as u32) as usize;
                    std::ptr::copy_nonoverlapping(atlas.pixels[src..].as_ptr(), dst.add((row * w) as usize), w as usize);
                }
                let to_copy = vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .src_access_mask(vk::AccessFlags2::NONE)
                    .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .old_layout(from)
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .image(self.atlas)
                    .subresource_range(range);
                device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_copy)));
                let region = vk::BufferImageCopy::default()
                    .buffer_row_length(w)
                    .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
                    .image_offset(vk::Offset3D { x: dirty.x0, y: dirty.y0, z: 0 })
                    .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
                device.cmd_copy_buffer_to_image(cmd, staging.buffer, self.atlas, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);
                let to_read = vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::COPY)
                    .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                    .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .image(self.atlas)
                    .subresource_range(range);
                device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_read)));
            }
            device.end_command_buffer(cmd)?;
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(cmd)];
            device.queue_submit2(self.queue, &[vk::SubmitInfo2::default().command_buffer_infos(&cmds)], self.upload_fence)?;
            self.atlas_ready = true;
            Ok(())
        }
    }

    /// Draws `batches` whole into an image of its own, `w`×`h`, on `background`, and reads it
    /// back: its pixels as RGBA, rows top down (a screenshot). Waits for the GPU.
    pub fn capture(&mut self, w: u32, h: u32, background: [f32; 4], batches: &[Batch], textures: &crate::images::TextureWork) -> Result<Vec<u8>> {
        unsafe {
            let device = self.device.clone();
            let format = self.format;
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width: w, height: h, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC);
            let image = device.create_image(&info, None)?;
            let req = device.get_image_memory_requirements(image);
            let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
            let memory = device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)?;
            device.bind_image_memory(image, memory, 0)?;
            let view = device.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(color_range()), None)?;
            let total: usize = batches.iter().map(|b| b.instances.len()).sum();
            let ibuf = self.host_buffer((total.max(1) * size_of::<Instance>()) as u64, vk::BufferUsageFlags::VERTEX_BUFFER)?;
            let mut at = 0usize;
            for b in batches {
                std::ptr::copy_nonoverlapping(b.instances.as_ptr(), (ibuf.ptr as *mut Instance).add(at), b.instances.len());
                at += b.instances.len();
            }
            let out = self.host_buffer(w as u64 * h as u64 * 4, vk::BufferUsageFlags::TRANSFER_DST)?;
            // The upload's command buffer, once the last upload is done.
            device.wait_for_fences(&[self.upload_fence], true, u64::MAX)?;
            device.reset_fences(&[self.upload_fence])?;
            let cmd = self.upload_cmd;
            device.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())?;
            self.release_textures(&textures.released)?;
            device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let mut staging = Vec::new();
            self.record_uploads(cmd, &textures.uploads, &mut staging)?;
            let barrier = |old, new, src_stage, src_access, dst_stage, dst_access| {
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(src_stage)
                    .src_access_mask(src_access)
                    .dst_stage_mask(dst_stage)
                    .dst_access_mask(dst_access)
                    .old_layout(old)
                    .new_layout(new)
                    .image(image)
                    .subresource_range(color_range())
            };
            let to_draw = barrier(vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE, vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, vk::AccessFlags2::COLOR_ATTACHMENT_WRITE);
            device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_draw)));
            let attachment = vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue { color: vk::ClearColorValue { float32: background } });
            let extent = vk::Extent2D { width: w, height: h };
            let whole = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent };
            device.cmd_begin_rendering(cmd, &vk::RenderingInfo::default().render_area(whole).layer_count(1).color_attachments(std::slice::from_ref(&attachment)));
            device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            device.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.set], &[]);
            let push = [w as f32, h as f32, ATLAS_SIZE as f32, ATLAS_SIZE as f32];
            device.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::VERTEX, 0, std::slice::from_raw_parts(push.as_ptr().cast(), 16));
            device.cmd_bind_vertex_buffers(cmd, 0, &[ibuf.buffer], &[0]);
            let bounds = Rect::new(0, 0, w as i32, h as i32);
            self.record_batches(cmd, batches, bounds, None);
            device.cmd_end_rendering(cmd);
            let to_copy = barrier(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, vk::AccessFlags2::COLOR_ATTACHMENT_WRITE, vk::PipelineStageFlags2::COPY, vk::AccessFlags2::TRANSFER_READ);
            device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_copy)));
            let region = vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
                .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
            device.cmd_copy_image_to_buffer(cmd, image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, out.buffer, &[region]);
            device.end_command_buffer(cmd)?;
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(cmd)];
            device.queue_submit2(self.queue, &[vk::SubmitInfo2::default().command_buffer_infos(&cmds)], self.upload_fence)?;
            device.wait_for_fences(&[self.upload_fence], true, u64::MAX)?;
            let mut rgba = std::slice::from_raw_parts(out.ptr as *const u8, (w * h * 4) as usize).to_vec();
            if format == vk::Format::B8G8R8A8_UNORM || format == vk::Format::B8G8R8A8_SRGB {
                for p in rgba.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
            }
            self.free_buffer(out);
            self.free_buffer(ibuf);
            for b in staging {
                self.free_buffer(b);
            }
            device.destroy_image_view(view, None);
            device.destroy_image(image, None);
            device.free_memory(memory, None);
            Ok(rgba)
        }
    }

    /// Frees the textures of `slots` (pictures no longer shown): the GPU first finishes what it
    /// draws with them.
    fn release_textures(&self, slots: &[u32]) -> Result<()> {
        if slots.is_empty() {
            return Ok(());
        }
        unsafe {
            self.device.device_wait_idle()?;
            let mut textures = self.textures.borrow_mut();
            for &slot in slots {
                if let Some(t) = textures.get_mut(slot as usize).and_then(Option::take) {
                    self.device.free_descriptor_sets(self.texture_pool, &[t.set])?;
                    self.device.destroy_image_view(t.view, None);
                    self.device.destroy_image(t.image, None);
                    self.device.free_memory(t.memory, None);
                }
            }
        }
        Ok(())
    }

    /// Records into `cmd` the making of each texture `uploads` asks for: its pixels copied in,
    /// its smaller copies made from them, all ready to sample by the drawing after. The staging
    /// buffers go into `keep`, to free once `cmd` is done.
    fn record_uploads(&self, cmd: vk::CommandBuffer, uploads: &[(u32, crate::images::ImageData)], keep: &mut Vec<Buffer>) -> Result<()> {
        unsafe {
            let d = &self.device;
            for (slot, data) in uploads {
                let (mut w, mut h) = data.size();
                let mut halved: Option<Vec<u8>> = None;
                while w.max(h) > MAX_TEXTURE {
                    let (nw, nh, px) = crate::images::halve(w, h, halved.as_deref().unwrap_or(data.pixels()));
                    (w, h, halved) = (nw, nh, Some(px));
                }
                let (w, h) = (w.max(1), h.max(1));
                let pixels = halved.as_deref().unwrap_or(data.pixels());
                let staging = self.host_buffer((w as u64 * h as u64 * 4).max(4), vk::BufferUsageFlags::TRANSFER_SRC)?;
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), staging.ptr as *mut u8, pixels.len().min((w * h * 4) as usize));
                let levels = crate::images::mip_levels(w, h);
                let format = vk::Format::R8G8B8A8_UNORM;
                let info = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D { width: w, height: h, depth: 1 })
                    .mip_levels(levels)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC);
                let image = d.create_image(&info, None)?;
                let req = d.get_image_memory_requirements(image);
                let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
                let memory = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)?;
                d.bind_image_memory(image, memory, 0)?;
                let range = |base: u32, count: u32| vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: base, level_count: count, base_array_layer: 0, layer_count: 1 };
                let barrier = |r: vk::ImageSubresourceRange, old, new, src_stage, src_access, dst_stage, dst_access| {
                    vk::ImageMemoryBarrier2::default().src_stage_mask(src_stage).src_access_mask(src_access).dst_stage_mask(dst_stage).dst_access_mask(dst_access).old_layout(old).new_layout(new).image(image).subresource_range(r)
                };
                use vk::{AccessFlags2 as A, ImageLayout as L, PipelineStageFlags2 as S};
                let b = barrier(range(0, levels), L::UNDEFINED, L::TRANSFER_DST_OPTIMAL, S::NONE, A::NONE, S::COPY | S::BLIT, A::TRANSFER_WRITE);
                d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&b)));
                let region = vk::BufferImageCopy::default()
                    .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
                    .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
                d.cmd_copy_buffer_to_image(cmd, staging.buffer, image, L::TRANSFER_DST_OPTIMAL, &[region]);
                // Each smaller copy blitted from the one before.
                let (mut lw, mut lh) = (w as i32, h as i32);
                for level in 1..levels {
                    let b = barrier(range(level - 1, 1), L::TRANSFER_DST_OPTIMAL, L::TRANSFER_SRC_OPTIMAL, S::COPY | S::BLIT, A::TRANSFER_WRITE, S::BLIT, A::TRANSFER_READ);
                    d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&b)));
                    let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
                    let layers = |m: u32| vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: m, base_array_layer: 0, layer_count: 1 };
                    let blit = vk::ImageBlit::default()
                        .src_subresource(layers(level - 1))
                        .src_offsets([vk::Offset3D { x: 0, y: 0, z: 0 }, vk::Offset3D { x: lw, y: lh, z: 1 }])
                        .dst_subresource(layers(level))
                        .dst_offsets([vk::Offset3D { x: 0, y: 0, z: 0 }, vk::Offset3D { x: nw, y: nh, z: 1 }]);
                    d.cmd_blit_image(cmd, image, L::TRANSFER_SRC_OPTIMAL, image, L::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::LINEAR);
                    (lw, lh) = (nw, nh);
                }
                let mut to_read = vec![barrier(range(levels - 1, 1), L::TRANSFER_DST_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL, S::COPY | S::BLIT, A::TRANSFER_WRITE, S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ)];
                if levels > 1 {
                    to_read.push(barrier(range(0, levels - 1), L::TRANSFER_SRC_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL, S::BLIT, A::TRANSFER_READ, S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ));
                }
                d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(&to_read));
                let view = d.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range(0, levels)), None)?;
                let layouts = [self.set_layout];
                let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.texture_pool).set_layouts(&layouts))?[0];
                let atlas = [vk::DescriptorImageInfo::default().image_view(self.atlas_view).image_layout(L::SHADER_READ_ONLY_OPTIMAL)];
                let atlas_sampler = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
                let picture = [vk::DescriptorImageInfo::default().image_view(view).image_layout(L::SHADER_READ_ONLY_OPTIMAL)];
                let picture_sampler = [vk::DescriptorImageInfo::default().sampler(self.image_sampler)];
                let writes = [
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&atlas),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&atlas_sampler),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&picture),
                    vk::WriteDescriptorSet::default().dst_set(set).dst_binding(3).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&picture_sampler),
                ];
                d.update_descriptor_sets(&writes, &[]);
                let mut textures = self.textures.borrow_mut();
                if textures.len() <= *slot as usize {
                    textures.resize_with(*slot as usize + 1, || None);
                }
                textures[*slot as usize] = Some(Texture { image, memory, view, set });
                keep.push(staging);
            }
        }
        Ok(())
    }

    /// Records the draws of `batches`' instances (from instance `first` in the bound buffer),
    /// each batch under its scissor within `bounds`, binding a picture's texture where its
    /// instances need it; `clear`, the clear colour to wipe each scissor with first.
    unsafe fn record_batches(&self, cmd: vk::CommandBuffer, batches: &[Batch], bounds: Rect, clear: Option<vk::ClearValue>) {
        unsafe {
            let d = &self.device;
            let textures = self.textures.borrow();
            let mut bound: Option<u32> = None;
            let mut first = 0u32;
            for b in batches {
                let s = b.scissor.intersect(&bounds);
                let n = b.instances.len() as u32;
                if !s.is_empty() {
                    let rect = vk::Rect2D { offset: vk::Offset2D { x: s.x0, y: s.y0 }, extent: vk::Extent2D { width: s.width() as u32, height: s.height() as u32 } };
                    if let Some(clear) = clear {
                        let att = vk::ClearAttachment { aspect_mask: vk::ImageAspectFlags::COLOR, color_attachment: 0, clear_value: clear };
                        d.cmd_clear_attachments(cmd, &[att], &[vk::ClearRect { rect, base_array_layer: 0, layer_count: 1 }]);
                    }
                    if n > 0 {
                        d.cmd_set_scissor(cmd, 0, &[rect]);
                        // Runs of instances that one descriptor set draws: a picture changes it.
                        let mut start = 0usize;
                        while start < b.instances.len() {
                            let mut end = start;
                            let mut want: Option<u32> = None;
                            while end < b.instances.len() {
                                if let Some(slot) = b.instances[end].image_slot() {
                                    if want.is_some_and(|w| w != slot) {
                                        break;
                                    }
                                    want = Some(slot);
                                }
                                end += 1;
                            }
                            if let Some(slot) = want
                                && bound != Some(slot)
                            {
                                // A picture whose texture is missing draws with the atlas: no crash.
                                let set = textures.get(slot as usize).and_then(Option::as_ref).map_or(self.set, |t| t.set);
                                d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[set], &[]);
                                bound = Some(slot);
                            }
                            d.cmd_draw(cmd, 4, (end - start) as u32, 0, first + start as u32);
                            start = end;
                        }
                    }
                }
                first += n;
            }
        }
    }

    fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> Result<u32> {
        (0..self.mem_props.memory_type_count)
            .find(|&i| bits & (1 << i) != 0 && self.mem_props.memory_types[i as usize].property_flags.contains(flags))
            .ok_or_else(|| "no suitable memory type".into())
    }

    fn host_buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<Buffer> {
        unsafe {
            let buffer = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None)?;
            let req = self.device.get_buffer_memory_requirements(buffer);
            let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
            let memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)?;
            self.device.bind_buffer_memory(buffer, memory, 0)?;
            let ptr = self.device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?;
            Ok(Buffer { buffer, memory, ptr, size })
        }
    }

    fn free_buffer(&self, b: Buffer) {
        unsafe {
            self.device.destroy_buffer(b.buffer, None);
            self.device.free_memory(b.memory, None);
        }
    }

    fn create_atlas(&mut self) -> Result<()> {
        unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8_UNORM)
                .extent(vk::Extent3D { width: ATLAS_SIZE, height: ATLAS_SIZE, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST);
            self.atlas = self.device.create_image(&info, None)?;
            let req = self.device.get_image_memory_requirements(self.atlas);
            let ty = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
            self.atlas_memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)?;
            self.device.bind_image_memory(self.atlas, self.atlas_memory, 0)?;
            self.atlas_view = self.device.create_image_view(
                &vk::ImageViewCreateInfo::default().image(self.atlas).view_type(vk::ImageViewType::TYPE_2D).format(vk::Format::R8_UNORM).subresource_range(color_range()),
                None,
            )?;
            let image_info = [vk::DescriptorImageInfo::default().image_view(self.atlas_view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let sampler_info = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
            let image_sampler_info = [vk::DescriptorImageInfo::default().sampler(self.image_sampler)];
            let writes = [
                vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image_info),
                vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&sampler_info),
                vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(2).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image_info),
                vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(3).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&image_sampler_info),
            ];
            self.device.update_descriptor_sets(&writes, &[]);
            Ok(())
        }
    }

    fn create_pipeline(&mut self) -> Result<()> {
        unsafe {
            let d = &self.device;
            // Glyph quads sit on whole pixels, so their texels map one to one: nearest is exact.
            self.sampler = d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::LINEAR).min_filter(vk::Filter::LINEAR), None)?;
            self.image_sampler = d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .max_lod(vk::LOD_CLAMP_NONE),
                None,
            )?;
            let binding = |i: u32, ty: vk::DescriptorType| vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT);
            // The glyph atlas and its sampler; a picture and its sampler (the atlas again where
            // no picture is drawn).
            let bindings = [binding(0, vk::DescriptorType::SAMPLED_IMAGE), binding(1, vk::DescriptorType::SAMPLER), binding(2, vk::DescriptorType::SAMPLED_IMAGE), binding(3, vk::DescriptorType::SAMPLER)];
            self.set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?;
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 2 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 2 },
            ];
            self.pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None)?;
            let texture_sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 2 * MAX_TEXTURES },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 2 * MAX_TEXTURES },
            ];
            self.texture_pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET).max_sets(MAX_TEXTURES).pool_sizes(&texture_sizes), None)?;
            let layouts = [self.set_layout];
            self.set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.pool).set_layouts(&layouts))?[0];
            let push = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::VERTEX, offset: 0, size: 16 }];
            self.layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push), None)?;

            let code = ash::util::read_spv(&mut Cursor::new(&include_bytes!("../shaders/ui.spv")[..]))?;
            let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)?;
            let stages = [
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(module).name(c"vs_main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(module).name(c"fs_main"),
            ];
            let binding = [vk::VertexInputBindingDescription { binding: 0, stride: size_of::<Instance>() as u32, input_rate: vk::VertexInputRate::INSTANCE }];
            let attrs: Vec<_> = (0..5).map(|i| vk::VertexInputAttributeDescription { location: i, binding: 0, format: vk::Format::R32G32B32A32_SFLOAT, offset: i * 16 }).collect();
            let vertex_input = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&binding).vertex_attribute_descriptions(&attrs);
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
            let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let blend = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend);
            let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dynamic_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
            let formats = [self.format];
            let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex_input)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&multisample)
                .color_blend_state(&blend_state)
                .dynamic_state(&dynamic_state)
                .layout(self.layout)
                .push_next(&mut rendering);
            self.pipeline = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, e)| e)?[0];
            d.destroy_shader_module(module, None);
            Ok(())
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(b) = self.staging.take() {
                self.free_buffer(b);
            }
            for t in self.textures.get_mut().drain(..).flatten() {
                self.device.destroy_image_view(t.view, None);
                self.device.destroy_image(t.image, None);
                self.device.free_memory(t.memory, None);
            }
            self.device.destroy_descriptor_pool(self.texture_pool, None);
            self.device.destroy_sampler(self.image_sampler, None);
            self.device.destroy_fence(self.upload_fence, None);
            self.device.destroy_command_pool(self.upload_pool, None);
            self.device.destroy_pipeline(self.pipeline, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_descriptor_pool(self.pool, None);
            self.device.destroy_descriptor_set_layout(self.set_layout, None);
            self.device.destroy_sampler(self.sampler, None);
            self.device.destroy_image_view(self.atlas_view, None);
            self.device.destroy_image(self.atlas, None);
            self.device.free_memory(self.atlas_memory, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

/// A present mode's name as Vulkan spells it (ash's `Debug`, without compiling ash's `Debug` for
/// every Vulkan type).
fn present_mode_name(mode: vk::PresentModeKHR) -> &'static str {
    use vk::PresentModeKHR as M;
    match mode {
        M::MAILBOX => "MAILBOX",
        M::FIFO => "FIFO",
        M::FIFO_RELAXED => "FIFO_RELAXED",
        M::IMMEDIATE => "IMMEDIATE",
        _ => "another present mode",
    }
}

impl Target {
    /// Its size, physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.extent.width, self.extent.height)
    }

    /// Whether a present shows its frame at the next refresh in place of one still waiting: then
    /// presenting never waits for the screen.
    pub fn replaces_waiting(&self) -> bool {
        self.present_mode == vk::PresentModeKHR::MAILBOX
    }

    pub fn present_mode_name(&self) -> &'static str {
        present_mode_name(self.present_mode)
    }

    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// Makes the swapchain (again) at `width`×`height` physical pixels. Every image's content
    /// is then unknown.
    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<()> {
        unsafe {
            gpu.device.device_wait_idle()?;
            let caps = gpu.surface_fn.get_physical_device_surface_capabilities(gpu.pdev, self.surface)?;
            let modes = gpu.surface_fn.get_physical_device_surface_present_modes(gpu.pdev, self.surface)?;
            // The run loop paces frames by the compositor's frame callbacks, so presents never
            // need to block: mailbox when there is one. ZAX_FIFO=1 for the plain queue.
            self.present_mode = if std::env::var_os("ZAX_FIFO").is_none() && modes.contains(&vk::PresentModeKHR::MAILBOX) { vk::PresentModeKHR::MAILBOX } else { vk::PresentModeKHR::FIFO };
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: height.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            // ZAX_IMAGES: how many images to ask for (at least the minimum); default the minimum + 1.
            let mut count = std::env::var("ZAX_IMAGES").ok().and_then(|v| v.parse().ok()).map_or(caps.min_image_count + 1, |n: u32| n.max(caps.min_image_count));
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let alpha = if self.transparent && caps.supported_composite_alpha.contains(vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED) {
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED
            } else {
                vk::CompositeAlphaFlagsKHR::OPAQUE
            };
            let old = self.swapchain;
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(self.surface)
                .min_image_count(count)
                .image_format(gpu.format)
                .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
                .composite_alpha(alpha)
                .present_mode(self.present_mode)
                .clipped(true)
                .old_swapchain(old);
            self.swapchain = gpu.swapchain_fn.create_swapchain(&info, None)?;
            self.destroy_swapchain_parts(gpu);
            if old != vk::SwapchainKHR::null() {
                gpu.swapchain_fn.destroy_swapchain(old, None);
            }
            self.extent = extent;
            self.images = gpu.swapchain_fn.get_swapchain_images(self.swapchain)?;
            for &image in &self.images {
                let view = gpu.device.create_image_view(
                    &vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(gpu.format).subresource_range(color_range()),
                    None,
                )?;
                self.views.push(view);
                self.render_done.push(gpu.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
            }
            Ok(())
        }
    }

    fn destroy_swapchain_parts(&mut self, gpu: &Gpu) {
        unsafe {
            for view in self.views.drain(..) {
                gpu.device.destroy_image_view(view, None);
            }
            for s in self.render_done.drain(..) {
                gpu.device.destroy_semaphore(s, None);
            }
        }
        self.images.clear();
    }

    /// The next image to draw into; `None` when the swapchain is out of date (make it again).
    pub fn acquire(&mut self, gpu: &Gpu) -> Result<Option<u32>> {
        unsafe {
            let f = &self.frames[self.frame];
            gpu.device.wait_for_fences(&[f.fence], true, u64::MAX)?;
            match gpu.swapchain_fn.acquire_next_image(self.swapchain, u64::MAX, f.acquired, vk::Fence::null()) {
                Ok((index, _suboptimal)) => Ok(Some(index)),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
    }

    /// Records, submits and presents a frame into the image `acquire` gave. Returns false when
    /// the swapchain turned out of date.
    pub fn draw(&mut self, gpu: &Gpu, draw: &FrameDraw) -> Result<bool> {
        unsafe {
            let fi = self.frame;
            self.frame = (self.frame + 1) % FRAMES_IN_FLIGHT;
            let image = draw.image as usize;
            let device = gpu.device.clone();
            device.reset_fences(&[self.frames[fi].fence])?;
            device.reset_command_pool(self.frames[fi].pool, vk::CommandPoolResetFlags::empty())?;
            let cmd = self.frames[fi].cmd;
            for b in std::mem::take(&mut self.frames[fi].staging) {
                gpu.free_buffer(b);
            }
            gpu.release_textures(&draw.textures.released)?;
            device.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let mut staging = Vec::new();
            gpu.record_uploads(cmd, &draw.textures.uploads, &mut staging)?;
            self.frames[fi].staging = staging;

            // The instances, all batches one after the other.
            let total: usize = draw.batches.iter().map(|b| b.instances.len()).sum();
            let bytes = (total.max(1) * size_of::<Instance>()) as u64;
            if self.frames[fi].instances.as_ref().is_none_or(|b| b.size < bytes) {
                if let Some(old) = self.frames[fi].instances.take() {
                    gpu.free_buffer(old);
                }
                self.frames[fi].instances = Some(gpu.host_buffer(bytes.next_power_of_two().max(64 * 1024), vk::BufferUsageFlags::VERTEX_BUFFER)?);
            }
            let ibuf = self.frames[fi].instances.as_ref().unwrap();
            let mut at = 0usize;
            for b in draw.batches {
                let dst = (ibuf.ptr as *mut Instance).add(at);
                std::ptr::copy_nonoverlapping(b.instances.as_ptr(), dst, b.instances.len());
                at += b.instances.len();
            }

            // The image: its kept content (it was presented before) unless drawn whole.
            let old_layout = if draw.full { vk::ImageLayout::UNDEFINED } else { vk::ImageLayout::PRESENT_SRC_KHR };
            let to_draw = vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags2::NONE)
                .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .old_layout(old_layout)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .image(self.images[image])
                .subresource_range(color_range());
            device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_draw)));

            let clear = vk::ClearValue { color: vk::ClearColorValue { float32: draw.background } };
            let attachment = vk::RenderingAttachmentInfo::default()
                .image_view(self.views[image])
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(if draw.full { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD })
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(clear);
            let whole = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: self.extent };
            device.cmd_begin_rendering(cmd, &vk::RenderingInfo::default().render_area(whole).layer_count(1).color_attachments(std::slice::from_ref(&attachment)));
            device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, gpu.pipeline);
            device.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: self.extent.width as f32, height: self.extent.height as f32, min_depth: 0.0, max_depth: 1.0 }]);
            device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, gpu.layout, 0, &[gpu.set], &[]);
            let push = [self.extent.width as f32, self.extent.height as f32, ATLAS_SIZE as f32, ATLAS_SIZE as f32];
            device.cmd_push_constants(cmd, gpu.layout, vk::ShaderStageFlags::VERTEX, 0, std::slice::from_raw_parts(push.as_ptr().cast(), 16));
            device.cmd_bind_vertex_buffers(cmd, 0, &[ibuf.buffer], &[0]);

            let bounds = Rect::new(0, 0, self.extent.width as i32, self.extent.height as i32);
            gpu.record_batches(cmd, draw.batches, bounds, (!draw.full).then_some(clear));
            device.cmd_end_rendering(cmd);

            let to_present = vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_access_mask(vk::AccessFlags2::NONE)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .image(self.images[image])
                .subresource_range(color_range());
            device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(std::slice::from_ref(&to_present)));
            device.end_command_buffer(cmd)?;

            let wait = [vk::SemaphoreSubmitInfo::default().semaphore(self.frames[fi].acquired).stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)];
            let signal = [vk::SemaphoreSubmitInfo::default().semaphore(self.render_done[image]).stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)];
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(cmd)];
            let submit = vk::SubmitInfo2::default().wait_semaphore_infos(&wait).command_buffer_infos(&cmds).signal_semaphore_infos(&signal);
            device.queue_submit2(gpu.queue, &[submit], self.frames[fi].fence)?;

            let swapchains = [self.swapchain];
            let indices = [draw.image];
            let waits = [self.render_done[image]];
            let mut info = vk::PresentInfoKHR::default().wait_semaphores(&waits).swapchains(&swapchains).image_indices(&indices);
            let layers: Vec<vk::RectLayerKHR>;
            let region;
            let mut regions;
            if let (true, Some(damage)) = (gpu.incremental_present, draw.present_damage) {
                layers = damage
                    .iter()
                    .map(|r| r.intersect(&bounds))
                    .filter(|r| !r.is_empty())
                    .map(|r| vk::RectLayerKHR { offset: vk::Offset2D { x: r.x0, y: r.y0 }, extent: vk::Extent2D { width: r.width() as u32, height: r.height() as u32 }, layer: 0 })
                    .collect();
                region = [vk::PresentRegionKHR::default().rectangles(&layers)];
                regions = vk::PresentRegionsKHR::default().regions(&region);
                info = info.push_next(&mut regions);
            }
            match gpu.swapchain_fn.queue_present(gpu.queue, &info) {
                Ok(_) => Ok(true),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
                Err(e) => Err(e.into()),
            }
        }
    }

    /// Frees it; the GPU must outlive it.
    pub fn destroy(&mut self, gpu: &Gpu) {
        unsafe {
            let _ = gpu.device.device_wait_idle();
            for f in std::mem::take(&mut self.frames) {
                if let Some(b) = f.instances {
                    gpu.free_buffer(b);
                }
                for b in f.staging {
                    gpu.free_buffer(b);
                }
                gpu.device.destroy_fence(f.fence, None);
                gpu.device.destroy_semaphore(f.acquired, None);
                gpu.device.destroy_command_pool(f.pool, None);
            }
            self.destroy_swapchain_parts(gpu);
            if self.swapchain != vk::SwapchainKHR::null() {
                gpu.swapchain_fn.destroy_swapchain(self.swapchain, None);
                self.swapchain = vk::SwapchainKHR::null();
            }
            if self.surface != vk::SurfaceKHR::null() {
                gpu.surface_fn.destroy_surface(self.surface, None);
                self.surface = vk::SurfaceKHR::null();
            }
        }
    }
}

fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }
}
