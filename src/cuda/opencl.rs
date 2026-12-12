//! Any GPU with an OpenCL driver (NVIDIA's, AMD's, Intel's, Apple's): the same kernels,
//! compiled as OpenCL C by the driver when a run starts. As with CUDA nothing is linked: the
//! OpenCL library (`libOpenCL.so.1`, which finds each vendor's driver; on macOS the system's
//! framework) is opened at run time, and the calls used are declared here from Khronos's
//! `cl.h` for OpenCL 1.2, which every driver has.
//!
//! Two things differ from CUDA, and the kernels' macros and this file hide both. A kernel may
//! take no addresses inside a structure, so the arrays are its parameters after the
//! structure, which holds the numbers alone; and an array is a buffer the driver names, not
//! an address, so the addresses a [`Device`] hands out are those names. A compiler may fuse
//! products into sums unless told not to (NVIDIA's does): the source starts with the pragma
//! that says which.

use std::ffi::{CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail, ensure};

use super::driver::Library;
use super::{Args, Device, KERNELS, Kernel};
use crate::machine::{Listed, Listing};

/// The environment variable that names the OpenCL library, where the loader wouldn't find it.
pub const OPENCL_VARIABLE: &str = "VIBE_RATIONS_OPENCL";

/// The environment variable that picks a device by a part of its name or its platform's,
/// whatever its case, instead of the first GPU: `VIBE_RATIONS_OPENCL_DEVICE=intel`.
pub const OPENCL_DEVICE_VARIABLE: &str = "VIBE_RATIONS_OPENCL_DEVICE";

/// The environment variable whose words are added to the options the driver's compiler
/// gets, for trying what a driver makes of them (`-cl-opt-disable`).
pub const OPENCL_OPTIONS_VARIABLE: &str = "VIBE_RATIONS_OPENCL_OPTIONS";

/// A kernel that tells what a driver's compiler does to arithmetic it was asked to leave
/// alone: a product and a sum that differ when fused, a sum that differs when reordered,
/// a product that is a denormal number, and quotients, which a GPU may round its own way.
const PROBE: &str = "\
#pragma OPENCL FP_CONTRACT OFF
__kernel void probe(__global float *x)
{
    x[8] = x[0] * x[1] + x[2];
    x[9] = x[3] + x[4] + x[5];
    x[10] = x[6] * x[7];
    for (int i = 0; i < 32; i++)
        x[75 + i] = x[11 + i] / x[43 + i];
}
";

/// Platforms, devices, contexts, queues, buffers, programs and kernels are all pointers.
type Handle = *mut c_void;

/// `clGetPlatformInfo` and `clGetDeviceInfo`: what to ask about, which fact, room for the
/// answer, the answer, and its size.
type Info = unsafe extern "C" fn(Handle, u32, usize, *mut c_void, *mut usize) -> i32;

/// The calls: `cl_int` and `cl_uint` are 32 bits, `cl_bool` is a `cl_uint`, bit fields are 64
/// bits and sizes are `size_t`.
#[derive(Clone, Copy)]
struct Api {
    platforms: unsafe extern "C" fn(u32, *mut Handle, *mut u32) -> i32,
    platform_info: Info,
    devices: unsafe extern "C" fn(Handle, u64, u32, *mut Handle, *mut u32) -> i32,
    device_info: Info,
    #[allow(clippy::type_complexity)]
    context: unsafe extern "C" fn(
        *const isize,
        u32,
        *const Handle,
        *const c_void,
        *mut c_void,
        *mut i32,
    ) -> Handle,
    queue: unsafe extern "C" fn(Handle, Handle, u64, *mut i32) -> Handle,
    buffer: unsafe extern "C" fn(Handle, u64, usize, *mut c_void, *mut i32) -> Handle,
    program:
        unsafe extern "C" fn(Handle, u32, *const *const c_char, *const usize, *mut i32) -> Handle,
    #[allow(clippy::type_complexity)]
    build: unsafe extern "C" fn(
        Handle,
        u32,
        *const Handle,
        *const c_char,
        *const c_void,
        *mut c_void,
    ) -> i32,
    build_info: unsafe extern "C" fn(Handle, Handle, u32, usize, *mut c_void, *mut usize) -> i32,
    kernel: unsafe extern "C" fn(Handle, *const c_char, *mut i32) -> Handle,
    argument: unsafe extern "C" fn(Handle, u32, usize, *const c_void) -> i32,
    #[allow(clippy::type_complexity)]
    enqueue: unsafe extern "C" fn(
        Handle,
        Handle,
        u32,
        *const usize,
        *const usize,
        *const usize,
        u32,
        *const Handle,
        *mut Handle,
    ) -> i32,
    #[allow(clippy::type_complexity)]
    read: unsafe extern "C" fn(
        Handle,
        Handle,
        u32,
        usize,
        usize,
        *mut c_void,
        u32,
        *const Handle,
        *mut Handle,
    ) -> i32,
    #[allow(clippy::type_complexity)]
    write: unsafe extern "C" fn(
        Handle,
        Handle,
        u32,
        usize,
        usize,
        *const c_void,
        u32,
        *const Handle,
        *mut Handle,
    ) -> i32,
    flush: unsafe extern "C" fn(Handle) -> i32,
    finish: unsafe extern "C" fn(Handle) -> i32,
    release_buffer: unsafe extern "C" fn(Handle) -> i32,
    release_kernel: unsafe extern "C" fn(Handle) -> i32,
    release_program: unsafe extern "C" fn(Handle) -> i32,
    release_queue: unsafe extern "C" fn(Handle) -> i32,
    release_context: unsafe extern "C" fn(Handle) -> i32,
}

impl Api {
    fn load(l: &Library) -> Result<Self> {
        // SAFETY (all): each type is the function's in cl.h.
        unsafe {
            Ok(Self {
                platforms: l.function("clGetPlatformIDs")?,
                platform_info: l.function("clGetPlatformInfo")?,
                devices: l.function("clGetDeviceIDs")?,
                device_info: l.function("clGetDeviceInfo")?,
                context: l.function("clCreateContext")?,
                queue: l.function("clCreateCommandQueue")?,
                buffer: l.function("clCreateBuffer")?,
                program: l.function("clCreateProgramWithSource")?,
                build: l.function("clBuildProgram")?,
                build_info: l.function("clGetProgramBuildInfo")?,
                kernel: l.function("clCreateKernel")?,
                argument: l.function("clSetKernelArg")?,
                enqueue: l.function("clEnqueueNDRangeKernel")?,
                read: l.function("clEnqueueReadBuffer")?,
                write: l.function("clEnqueueWriteBuffer")?,
                flush: l.function("clFlush")?,
                finish: l.function("clFinish")?,
                release_buffer: l.function("clReleaseMemObject")?,
                release_kernel: l.function("clReleaseKernel")?,
                release_program: l.function("clReleaseProgram")?,
                release_queue: l.function("clReleaseCommandQueue")?,
                release_context: l.function("clReleaseContext")?,
            })
        }
    }
}

/// An error for a call that returned `code`, unless it is CL_SUCCESS. OpenCL has no call that
/// names its errors: these are the ones a run can meet, from cl.h.
fn check(code: i32, what: &str) -> Result<()> {
    let name = match code {
        0 => return Ok(()),
        -1 => "CL_DEVICE_NOT_FOUND",
        -2 => "CL_DEVICE_NOT_AVAILABLE",
        -3 => "CL_COMPILER_NOT_AVAILABLE",
        -4 => "CL_MEM_OBJECT_ALLOCATION_FAILURE",
        -5 => "CL_OUT_OF_RESOURCES",
        -6 => "CL_OUT_OF_HOST_MEMORY",
        -11 => "CL_BUILD_PROGRAM_FAILURE",
        -30 => "CL_INVALID_VALUE",
        -34 => "CL_INVALID_CONTEXT",
        -38 => "CL_INVALID_MEM_OBJECT",
        -46 => "CL_INVALID_KERNEL_NAME",
        -49 => "CL_INVALID_ARG_INDEX",
        -50 => "CL_INVALID_ARG_VALUE",
        -51 => "CL_INVALID_ARG_SIZE",
        -52 => "CL_INVALID_KERNEL_ARGS",
        -54 => "CL_INVALID_WORK_GROUP_SIZE",
        -55 => "CL_INVALID_WORK_ITEM_SIZE",
        -61 => "CL_INVALID_BUFFER_SIZE",
        -63 => "CL_INVALID_GLOBAL_WORK_SIZE",
        -1001 => "CL_PLATFORM_NOT_FOUND_KHR",
        _ => return Err(anyhow!("{what}: OpenCL error {code}")),
    };
    Err(anyhow!("{what}: {name}"))
}

const CL_DEVICE_NOT_FOUND: i32 = -1;
/// What the library answers when no driver is registered with it.
const CL_PLATFORM_NOT_FOUND: i32 = -1001;

const CL_PLATFORM_NAME: u32 = 0x0902;
const CL_DEVICE_TYPE: u32 = 0x1000;
const CL_DEVICE_MAX_WORK_GROUP_SIZE: u32 = 0x1004;
const CL_DEVICE_MAX_WORK_ITEM_SIZES: u32 = 0x1005;
const CL_DEVICE_MAX_MEM_ALLOC_SIZE: u32 = 0x1010;
const CL_DEVICE_SINGLE_FP_CONFIG: u32 = 0x101B;
const CL_DEVICE_DOUBLE_FP_CONFIG: u32 = 0x1032;
const CL_DEVICE_GLOBAL_MEM_SIZE: u32 = 0x101F;
const CL_DEVICE_NAME: u32 = 0x102B;
const CL_DEVICE_VERSION: u32 = 0x102F;
const CL_DEVICE_TYPE_GPU: u64 = 1 << 2;
const CL_DEVICE_TYPE_ALL: u64 = 0xFFFF_FFFF;
/// The device computes with denormal numbers, as a CPU does.
const CL_FP_DENORM: u64 = 1 << 0;
/// The device can divide to the correctly rounded quotient, if its compiler is asked to.
const CL_FP_CORRECTLY_ROUNDED_DIVIDE_SQRT: u64 = 1 << 7;
/// Asks for it: OpenCL lets a quotient be 2.5 units in the last place off otherwise, and
/// NVIDIA's are (2026-11-30).
const ROUNDED: &str = "-cl-fp32-correctly-rounded-divide-sqrt";
const CL_MEM_READ_WRITE: u64 = 1 << 0;
const CL_PROGRAM_BUILD_LOG: u32 = 0x1183;
const CL_TRUE: u32 = 1;

/// A fact about a platform or a device, as bytes.
fn fact(get: Info, of: Handle, which: u32) -> Result<Vec<u8>> {
    let mut size = 0;
    // SAFETY: asking for the size first, then with that much room.
    unsafe {
        check(get(of, which, 0, null_mut(), &mut size), "OpenCL's facts")?;
        let mut out = vec![0u8; size];
        check(
            get(of, which, size, out.as_mut_ptr().cast(), null_mut()),
            "OpenCL's facts",
        )?;
        Ok(out)
    }
}

/// A fact that is text.
fn text(get: Info, of: Handle, which: u32) -> Result<String> {
    let bytes = fact(get, of, which)?;
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Ok(String::from_utf8_lossy(&bytes[..end]).trim().to_string())
}

/// A fact that is numbers of eight bytes: sizes and bit fields are, on the machines this runs
/// on.
fn numbers(get: Info, of: Handle, which: u32) -> Result<Vec<u64>> {
    let bytes = fact(get, of, which)?;
    ensure!(
        !bytes.is_empty() && bytes.len() % 8 == 0,
        "OpenCL's fact {which:#x} is {} bytes",
        bytes.len()
    );
    Ok(bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&c| u64::from_ne_bytes(c))
        .collect())
}

/// A device an OpenCL driver offers.
struct Found {
    device: Handle,
    name: String,
    platform: String,
    gpu: bool,
}

/// The OpenCL library: the one [`OPENCL_VARIABLE`] names, or the system's.
fn library() -> Result<Library> {
    let names = match std::env::var(OPENCL_VARIABLE) {
        Ok(path) if !path.trim().is_empty() => vec![path],
        _ => [
            "libOpenCL.so.1",
            "libOpenCL.so",
            "/System/Library/Frameworks/OpenCL.framework/OpenCL",
        ]
        .map(String::from)
        .to_vec(),
    };
    Library::open(&names).with_context(|| {
        format!(
            "no OpenCL here (libOpenCL.so.1 comes with a GPU's driver or the system's \
             ocl-icd; {OPENCL_VARIABLE} can name it)"
        )
    })
}

/// [`found`], one thread at a time: ocl-icd, the library on most Linux systems, answers that
/// it has no platforms while another thread's first call is still finding them.
fn listed(api: &Api) -> Result<Vec<Found>> {
    static LISTING: Mutex<()> = Mutex::new(());
    let _one = LISTING.lock().unwrap_or_else(|e| e.into_inner());
    found(api)
}

/// The GPUs the OpenCL drivers here offer, with their memory; a CPU's driver's devices are
/// left out. OpenCL has no way to ask how much memory is free.
pub fn gpus() -> Listing {
    let Ok(library) = library() else {
        return Listing::NoDriver;
    };
    let gpus = || -> Result<Option<Vec<Listed>>> {
        let api = Api::load(&library)?;
        let all = listed(&api)?;
        // The library finds the drivers: with none registered (ocl-icd alone) it has no
        // device of any kind.
        if all.is_empty() {
            return Ok(None);
        }
        let mut gpus = Vec::new();
        for f in all.into_iter().filter(|f| f.gpu) {
            gpus.push(Listed {
                memory: numbers(api.device_info, f.device, CL_DEVICE_GLOBAL_MEM_SIZE)?[0],
                // No capabilities at all is how a device says it has no double precision.
                doubles: numbers(api.device_info, f.device, CL_DEVICE_DOUBLE_FP_CONFIG)
                    .is_ok_and(|config| config.first().is_some_and(|&c| c != 0)),
                name: f.name,
                free: None,
            });
        }
        Ok(Some(gpus))
    };
    match gpus() {
        Ok(Some(gpus)) => Listing::Gpus(gpus),
        Ok(None) => Listing::NoDriver,
        Err(e) => Listing::Failed(e),
    }
}

/// Every device of every platform, in the library's order.
fn found(api: &Api) -> Result<Vec<Found>> {
    let mut all = Vec::new();
    let mut count = 0;
    // SAFETY: the calls as cl.h declares them: a count first, then room for as many.
    unsafe {
        let code = (api.platforms)(0, null_mut(), &mut count);
        if code == CL_PLATFORM_NOT_FOUND {
            return Ok(all);
        }
        check(code, "clGetPlatformIDs")?;
        let mut platforms = vec![null_mut(); count as usize];
        check(
            (api.platforms)(count, platforms.as_mut_ptr(), null_mut()),
            "clGetPlatformIDs",
        )?;
        for platform in platforms {
            let mut count = 0;
            let code = (api.devices)(platform, CL_DEVICE_TYPE_ALL, 0, null_mut(), &mut count);
            if code == CL_DEVICE_NOT_FOUND || (code == 0 && count == 0) {
                continue;
            }
            check(code, "clGetDeviceIDs")?;
            let mut devices = vec![null_mut(); count as usize];
            check(
                (api.devices)(
                    platform,
                    CL_DEVICE_TYPE_ALL,
                    count,
                    devices.as_mut_ptr(),
                    null_mut(),
                ),
                "clGetDeviceIDs",
            )?;
            let name = text(api.platform_info, platform, CL_PLATFORM_NAME)?;
            for device in devices {
                let kind = numbers(api.device_info, device, CL_DEVICE_TYPE)?[0];
                all.push(Found {
                    device,
                    name: text(api.device_info, device, CL_DEVICE_NAME)?,
                    platform: name.clone(),
                    gpu: kind & CL_DEVICE_TYPE_GPU != 0,
                });
            }
        }
    }
    Ok(all)
}

/// Arrays a kernel takes after its structure.
const ARRAYS: usize = Args::ADDRESSES;

/// What a driver made of the probe: whether it kept a product apart from the sum it feeds,
/// a sum's order, and a denormal number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
    products: bool,
    order: bool,
    denormals: bool,
    /// Whether its quotients are the correctly rounded ones.
    quotients: bool,
}

/// A device of this machine through its OpenCL driver, with a context and a queue of its own.
pub struct OpenCl {
    api: Api,
    device: Handle,
    context: Handle,
    queue: Handle,
    program: Handle,
    kernels: Option<[Handle; Kernel::ALL.len()]>,
    /// The buffers each kernel last took as its arrays, so that a launch sets only those that
    /// changed.
    taken: [[Option<u64>; ARRAYS]; Kernel::ALL.len()],
    /// What was allocated, with its size.
    buffers: Vec<(Handle, usize)>,
    /// A buffer to pass for an array a run hasn't got (no sponge, no sources yet): a kernel
    /// must be given every one of its parameters.
    nothing: Handle,
    name: String,
    platform: String,
    version: String,
    fused: bool,
    /// Whether it computes with denormal numbers.
    denormals: bool,
    /// Whether its compiler is asked for correctly rounded quotients ([`ROUNDED`]).
    rounded: bool,
    /// Whether it computes in double precision, which a gradient's sums need.
    doubles: bool,
    /// What its compiler did to the probe's arithmetic, asked to leave it alone.
    kept: Kept,
    /// The most threads in a group, and along each axis of one.
    group: usize,
    along: [usize; 3],
    /// The largest buffer it gives, and its memory.
    largest: usize,
    memory: usize,
    held: usize,
}

impl OpenCl {
    /// Opens the OpenCL library and makes a context on the first GPU, or on the device
    /// [`OPENCL_DEVICE_VARIABLE`] names; an error says what is missing.
    pub fn open() -> Result<Self> {
        Self::pick(false)
    }

    /// As [`OpenCl::open`], but without a GPU the first device of any kind will do: a CPU's
    /// driver runs the kernels too, which is how they are tested where there is no GPU.
    pub fn open_any() -> Result<Self> {
        Self::pick(true)
    }

    fn pick(any: bool) -> Result<Self> {
        let library = library()?;
        let api = Api::load(&library)?;
        let all = listed(&api)?;
        let list = || {
            let names: Vec<String> = all
                .iter()
                .map(|f| format!("{} ({})", f.name, f.platform))
                .collect();
            names.join(", ")
        };
        let wanted = std::env::var(OPENCL_DEVICE_VARIABLE)
            .ok()
            .map(|w| w.trim().to_lowercase())
            .filter(|w| !w.is_empty());
        let chosen = match &wanted {
            Some(part) => all
                .iter()
                .find(|f| {
                    format!("{} {}", f.name, f.platform)
                        .to_lowercase()
                        .contains(part)
                })
                .with_context(|| {
                    format!(
                        "{OPENCL_DEVICE_VARIABLE}={part} names none of the OpenCL devices here: {}",
                        list()
                    )
                })?,
            None => {
                ensure!(
                    !all.is_empty(),
                    "no OpenCL device here (no driver is registered with the OpenCL library)"
                );
                match all.iter().find(|f| f.gpu) {
                    Some(gpu) => gpu,
                    None if any => &all[0],
                    None => bail!(
                        "no GPU among the OpenCL devices here: {} ({OPENCL_DEVICE_VARIABLE} \
                         picks one by a part of its name)",
                        list()
                    ),
                }
            }
        };
        let device = chosen.device;
        let sizes = |which| -> Result<Vec<usize>> {
            Ok(numbers(api.device_info, device, which)?
                .into_iter()
                .map(|v| v as usize)
                .collect())
        };
        let along = sizes(CL_DEVICE_MAX_WORK_ITEM_SIZES)?;
        ensure!(along.len() >= 3, "a device of fewer than three dimensions");
        let config = numbers(api.device_info, device, CL_DEVICE_SINGLE_FP_CONFIG)?[0];
        // No capabilities at all is how a device says it has no double precision.
        let doubles = numbers(api.device_info, device, CL_DEVICE_DOUBLE_FP_CONFIG)
            .is_ok_and(|config| config.first().is_some_and(|&c| c != 0));
        let mut code = 0;
        // SAFETY: the calls as cl.h declares them; the device is one the library listed.
        let (context, queue, nothing) = unsafe {
            let context = (api.context)(null(), 1, &device, null(), null_mut(), &mut code);
            check(code, "clCreateContext")?;
            let queue = (api.queue)(context, device, 0, &mut code);
            check(code, "clCreateCommandQueue")?;
            let nothing = (api.buffer)(context, CL_MEM_READ_WRITE, 8, null_mut(), &mut code);
            check(code, "clCreateBuffer")?;
            (context, queue, nothing)
        };
        let mut opened = Self {
            api,
            device,
            context,
            queue,
            program: null_mut(),
            kernels: None,
            taken: [[None; ARRAYS]; Kernel::ALL.len()],
            buffers: Vec::new(),
            nothing,
            name: chosen.name.clone(),
            platform: chosen.platform.clone(),
            version: text(api.device_info, device, CL_DEVICE_VERSION)?,
            fused: false,
            denormals: config & CL_FP_DENORM != 0,
            rounded: config & CL_FP_CORRECTLY_ROUNDED_DIVIDE_SQRT != 0,
            doubles,
            kept: Kept {
                products: true,
                order: true,
                denormals: true,
                quotients: true,
            },
            group: sizes(CL_DEVICE_MAX_WORK_GROUP_SIZE)?[0],
            along: [along[0], along[1], along[2]],
            largest: sizes(CL_DEVICE_MAX_MEM_ALLOC_SIZE)?[0],
            memory: sizes(CL_DEVICE_GLOBAL_MEM_SIZE)?[0],
            held: 0,
        };
        opened.kept = opened.probe()?;
        Ok(opened)
    }

    /// Compiles `source` for the device with `options` and whatever
    /// [`OPENCL_OPTIONS_VARIABLE`] adds; an error comes with the compiler's words.
    fn build(&self, source: &str, options: &str) -> Result<Handle> {
        let source = CString::new(source)?;
        let more = std::env::var(OPENCL_OPTIONS_VARIABLE).unwrap_or_default();
        let rounded = if self.rounded { ROUNDED } else { "" };
        let options = CString::new(format!("{options} {rounded} {}", more.trim()))?;
        let mut code = 0;
        // SAFETY: the calls as cl.h declares them, on NUL-terminated strings that outlive
        // them; the build log is read into as much room as the driver asks for.
        unsafe {
            let text = source.as_ptr();
            let program = (self.api.program)(self.context, 1, &text, null(), &mut code);
            check(code, "clCreateProgramWithSource")?;
            let built = (self.api.build)(
                program,
                1,
                &self.device,
                options.as_ptr(),
                null(),
                null_mut(),
            );
            if let Err(e) = check(built, "compiling the kernels") {
                let api = self.api;
                let device = self.device;
                let log = move |of, which, size, out, back| {
                    // clGetProgramBuildInfo takes the device as well.
                    (api.build_info)(of, device, which, size, out, back)
                };
                let mut size = 0;
                log(program, CL_PROGRAM_BUILD_LOG, 0, null_mut(), &mut size);
                let mut words = vec![0u8; size];
                log(
                    program,
                    CL_PROGRAM_BUILD_LOG,
                    size,
                    words.as_mut_ptr().cast(),
                    null_mut(),
                );
                (self.api.release_program)(program);
                let words = String::from_utf8_lossy(&words);
                bail!("{e}\n{}", words.trim_end_matches('\0').trim_end());
            }
            Ok(program)
        }
    }

    /// Runs [`PROBE`] once: what this driver's compiler does to arithmetic it is asked to
    /// leave as written. The numbers reach it as data, so nothing is worked out beforehand.
    fn probe(&mut self) -> Result<Kept> {
        // 1 + 2⁻¹² squared is 1 + 2⁻¹¹ + 2⁻²⁴, which rounds to 1 + 2⁻¹¹: taking that away
        // leaves nothing, unless the product was never rounded. 1 + 10⁸ is 10⁸ in single
        // precision, so taking 10⁸ away leaves nothing, unless that was done first.
        let a = 1.0 + 2f32.powi(-12);
        let mut x = [7.0f32; 107];
        x[..8].copy_from_slice(&[a, a, -(a * a), 1.0, 1e8, -1e8, 1e-30, 1e-10]);
        // Thirty-two quotients of numbers of no special form.
        for i in 0..32 {
            x[11 + i] = 1.0 + 0.37 * i as f32 + 1.0 / (3 + i) as f32;
            x[43 + i] = 3.0 + 0.11 * (i * i) as f32;
        }
        let quotients: [f32; 32] = std::array::from_fn(|i| x[11 + i] / x[43 + i]);
        // A compiler that refuses the option its device offers is left without it.
        let program = match self.build(PROBE, "") {
            Err(_) if self.rounded => {
                self.rounded = false;
                self.build(PROBE, "")?
            }
            built => built?,
        };
        let at = self.alloc(size_of_val(&x))?;
        let (buffer, _) = self.buffer(at)?;
        let mut code = 0;
        let one = [1usize; 3];
        // SAFETY: the probe's one parameter is a buffer of this context, as long as the
        // kernel reads and writes; the queue copies what it needs.
        let ran = unsafe {
            (self.api.write)(
                self.queue,
                buffer,
                CL_TRUE,
                0,
                size_of_val(&x),
                x.as_ptr().cast(),
                0,
                null(),
                null_mut(),
            );
            let kernel = (self.api.kernel)(program, c"probe".as_ptr(), &mut code);
            let ran = check(code, "clCreateKernel").and_then(|()| {
                check(
                    (self.api.argument)(kernel, 0, size_of::<Handle>(), (&raw const buffer).cast()),
                    "clSetKernelArg",
                )?;
                check(
                    (self.api.enqueue)(
                        self.queue,
                        kernel,
                        3,
                        null(),
                        one.as_ptr(),
                        null(),
                        0,
                        null(),
                        null_mut(),
                    ),
                    "the probe",
                )?;
                check(
                    (self.api.read)(
                        self.queue,
                        buffer,
                        CL_TRUE,
                        0,
                        size_of_val(&x),
                        x.as_mut_ptr().cast(),
                        0,
                        null(),
                        null_mut(),
                    ),
                    "clEnqueueReadBuffer",
                )
            });
            if !kernel.is_null() {
                (self.api.release_kernel)(kernel);
            }
            (self.api.release_program)(program);
            ran
        };
        // The probe's buffer goes back, so a run's memory is counted from nothing.
        let (held, bytes) = self.buffers.pop().context("the probe's buffer")?;
        // SAFETY: the buffer made above, which nothing queued still uses.
        unsafe { (self.api.release_buffer)(held) };
        self.held -= bytes;
        ran?;
        Ok(Kept {
            products: x[8] == 0.0,
            order: x[9] == 0.0,
            denormals: x[10] != 0.0,
            quotients: x[75..] == quotients,
        })
    }

    /// Whether the driver's compiler, asked to, left the arithmetic as it is written and
    /// the device computes with denormal numbers: without either its results are not the
    /// CPU's bit for bit. An M1 Max has no denormal numbers, and its traces end 2 × 10⁻⁵ of
    /// their peak from the CPU's, which is more than those explain (2026-11-30).
    pub fn exact(&self) -> bool {
        let Kept {
            products,
            order,
            quotients,
            ..
        } = self.kept;
        !self.fused && products && order && quotients && self.denormals()
    }

    /// Whether the kernels may fuse products into sums ([`OpenCl::fuse`]).
    pub fn fused(&self) -> bool {
        self.fused
    }

    /// Lets the compiler fuse the kernels' products into sums, or not, as a device is opened
    /// ([`super::Cuda::fuse`]). Before the kernels are compiled.
    pub fn fuse(mut self, on: bool) -> Self {
        self.fused = on;
        self
    }

    /// Whether the device computes with denormal numbers, as the CPU does: without them its
    /// results are the CPU's bit for bit only while none arise.
    pub fn denormals(&self) -> bool {
        self.denormals && self.kept.denormals
    }

    /// The device as if it had no double precision, for a test of what such a device does.
    #[cfg(test)]
    pub(super) fn without_doubles(mut self) -> Self {
        self.doubles = false;
        self
    }

    /// The buffer the address `at` names, with its size; no address is the buffer that
    /// stands for a missing array.
    fn buffer(&self, at: u64) -> Result<(Handle, usize)> {
        if at == 0 {
            return Ok((self.nothing, 0));
        }
        self.buffers
            .iter()
            .copied()
            .find(|&(b, _)| b as u64 == at)
            .with_context(|| format!("{at:#x} is no buffer of this device"))
    }
}

impl Drop for OpenCl {
    fn drop(&mut self) {
        // SAFETY: what `pick`, `prepare` and `alloc` made, each released once, after the
        // queue has run everything that uses it.
        unsafe {
            (self.api.finish)(self.queue);
            for kernel in self.kernels.into_iter().flatten() {
                (self.api.release_kernel)(kernel);
            }
            if !self.program.is_null() {
                (self.api.release_program)(self.program);
            }
            for &(buffer, _) in &self.buffers {
                (self.api.release_buffer)(buffer);
            }
            (self.api.release_buffer)(self.nothing);
            (self.api.release_queue)(self.queue);
            (self.api.release_context)(self.context);
        }
    }
}

impl Device for OpenCl {
    fn name(&self) -> String {
        let arithmetic = match (self.fused, self.kept, self.denormals()) {
            (true, ..) => "products fused into sums: not the CPU's results bit for bit",
            (
                false,
                Kept {
                    products: false, ..
                },
                _,
            ) => {
                "its compiler fuses products into sums whatever it is told: close to the \
                 CPU's results, not the same bit for bit"
            }
            (false, Kept { order: false, .. }, _) => {
                "its compiler reorders sums whatever it is told: close to the CPU's results, \
                 not the same bit for bit"
            }
            (
                false,
                Kept {
                    quotients: false, ..
                },
                _,
            ) => {
                "its quotients are not the correctly rounded ones: close to the CPU's results, \
                 not the same bit for bit"
            }
            (false, _, true) => "the CPU's arithmetic",
            (false, _, false) => {
                "it has no denormal numbers, which a run meets ahead of its waves: close to \
                 the CPU's results, not the same bit for bit"
            }
        };
        format!(
            "{} ({}, {}; {arithmetic})",
            self.name, self.version, self.platform
        )
    }

    fn args_bytes(&self) -> usize {
        size_of::<Args>() - 8 * ARRAYS
    }

    fn doubles(&self) -> bool {
        self.doubles
    }

    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()> {
        // FP_CONTRACT is OpenCL C's word on fusing; a driver's default is its own.
        let contract = if self.fused { "ON" } else { "OFF" };
        let source = format!("#pragma OPENCL FP_CONTRACT {contract}\n{KERNELS}");
        // Without double precision the source leaves out what needs it.
        let doubles = if self.doubles { " -DDOUBLES=1" } else { "" };
        let options = format!("-DSTENCIL_L={half_length} -DMECHANISMS={mechanisms}{doubles}");
        let program = self.build(&source, &options)?;
        self.program = program;
        let mut code = 0;
        let mut kernels = [null_mut(); Kernel::ALL.len()];
        // SAFETY: the calls as cl.h declares them, on a program built for this device and
        // NUL-terminated names.
        unsafe {
            for (k, kernel) in kernels.iter_mut().zip(Kernel::ALL) {
                if kernel.needs_doubles() && !self.doubles {
                    continue;
                }
                let name = CString::new(kernel.name())?;
                *k = (self.api.kernel)(program, name.as_ptr(), &mut code);
                check(code, "clCreateKernel")?;
            }
        }
        self.kernels = Some(kernels);
        Ok(())
    }

    fn free_bytes(&mut self) -> Result<Option<usize>> {
        // OpenCL tells a device's memory, not how much of it is free: `alloc` holds the
        // run's arrays against that.
        Ok(None)
    }

    fn alloc(&mut self, bytes: usize) -> Result<u64> {
        let gib = |b: usize| b as f64 / (1u64 << 30) as f64;
        ensure!(
            bytes <= self.largest,
            "an array of {:.2} GiB is more than this device's driver gives one OpenCL buffer \
             ({:.2} GiB)",
            gib(bytes),
            gib(self.largest)
        );
        ensure!(
            self.held + bytes <= self.memory,
            "the run needs more than the {:.2} GiB of memory this device has",
            gib(self.memory)
        );
        let mut code = 0;
        // SAFETY: a buffer of the context, with no memory of ours behind it.
        let buffer = unsafe {
            (self.api.buffer)(
                self.context,
                CL_MEM_READ_WRITE,
                bytes.max(1),
                null_mut(),
                &mut code,
            )
        };
        check(code, "clCreateBuffer")
            .with_context(|| format!("allocating {bytes} bytes on the device"))?;
        self.buffers.push((buffer, bytes));
        self.held += bytes;
        Ok(buffer as u64)
    }

    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let (buffer, room) = self.buffer(to)?;
        ensure!(data.len() <= room, "{} bytes into {room}", data.len());
        // SAFETY: `data` is readable for its length, the buffer as long; the call returns
        // once it is copied.
        let code = unsafe {
            (self.api.write)(
                self.queue,
                buffer,
                CL_TRUE,
                0,
                data.len(),
                data.as_ptr().cast(),
                0,
                null(),
                null_mut(),
            )
        };
        check(code, "clEnqueueWriteBuffer")
    }

    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()> {
        if out.is_empty() {
            return Ok(());
        }
        let (buffer, room) = self.buffer(from)?;
        ensure!(out.len() <= room, "{} bytes out of {room}", out.len());
        // SAFETY: `out` is writable for its length, the buffer as long. The queue runs in
        // order, so the copy waits for the kernels launched before it, and the call for the
        // copy.
        let code = unsafe {
            (self.api.read)(
                self.queue,
                buffer,
                CL_TRUE,
                0,
                out.len(),
                out.as_mut_ptr().cast(),
                0,
                null(),
                null_mut(),
            )
        };
        check(code, "clEnqueueReadBuffer")
    }

    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()> {
        let kernels = self.kernels.context("the kernels are not compiled yet")?;
        let function = kernels[kernel as usize];
        ensure!(!function.is_null(), "{} is not compiled", kernel.name());
        let numbers = args.numbers();
        // SAFETY: the kernel's first parameter is the structure of the numbers, by value,
        // copied before the call returns; the others are buffers of this context.
        unsafe {
            check(
                (self.api.argument)(function, 0, numbers.len(), numbers.as_ptr().cast()),
                "clSetKernelArg",
            )?;
            for (q, at) in args.addresses().into_iter().enumerate() {
                if self.taken[kernel as usize][q] == Some(at) {
                    continue;
                }
                let (buffer, _) = self.buffer(at)?;
                check(
                    (self.api.argument)(
                        function,
                        q as u32 + 1,
                        size_of::<Handle>(),
                        (&raw const buffer).cast(),
                    ),
                    "clSetKernelArg",
                )?;
                self.taken[kernel as usize][q] = Some(at);
            }
        }
        // OpenCL counts threads, not blocks, and groups them as asked if the device can.
        let threads: [usize; 3] = std::array::from_fn(|a| grid[a] as usize * block[a] as usize);
        let group = block.map(|b| b as usize);
        let fits = group.iter().product::<usize>() <= self.group
            && group.iter().zip(self.along).all(|(&g, most)| g <= most);
        // SAFETY: three sizes each; the queue copies what it needs before returning.
        let code = unsafe {
            (self.api.enqueue)(
                self.queue,
                function,
                3,
                null(),
                threads.as_ptr(),
                if fits { group.as_ptr() } else { null() },
                0,
                null(),
                null_mut(),
            )
        };
        check(code, kernel.name()).with_context(|| {
            let [x, y, z] = block;
            format!("launching groups of {x} × {y} × {z} threads")
        })?;
        // Hand it to the device now, as CUDA does, rather than when something waits.
        // SAFETY: the queue made in `pick`.
        check(unsafe { (self.api.flush)(self.queue) }, "clFlush")
    }

    fn wait(&mut self) -> Result<()> {
        // SAFETY: the queue made in `pick`; it blocks until everything queued has run.
        check(unsafe { (self.api.finish)(self.queue) }, "clFinish")
    }
}
