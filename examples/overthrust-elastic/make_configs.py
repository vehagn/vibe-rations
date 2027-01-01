"""Writes this directory's configurations, the replication of Brossier, Operto & Virieux
(2009), "Seismic imaging of complex onshore structures by 2D elastic frequency-domain
full-waveform inversion" (Geophysics 74(6), WCC105): `python3 make_configs.py --line V D`,
where the line t = |offset| / V + D (m/s, s) is where every stage's time damping begins,
fitted to the observed traces' first breaks by first_breaks.py. Without --line it writes
true.toml alone, which the observed traces come from. With --name N as well it writes N.toml
alone, a variant of start.toml for screening what the paper did and start.toml doesn't:
--groups K keeps the first K bands, --iterations I sets each stage's, --gain P multiplies every
trace by (|offset| / 1 km)^P in every stage (`offset_gain`), and --probes R --smoothing S
divides by the Gauss-Newton Hessian's diagonal from R probes, smoothed over S m, instead of the
illumination (`hessian_probes`, `hessian_smoothing`). --twice runs each band's dampings
twice, the second time with the gain, as the paper's two steps; --smooth W smooths every step by a Gaussian of W m
(`update_smoothing`); --shots-every K keeps every K-th of their shots (4 by default) and then
also writes true-everyK.toml, whose traces the variant inverts; --onsets damps from each trace's
own first break, which first_breaks.py --onsets writes beside its traces, as the paper did,
instead of from the line.

What the paper leaves open, or what start.toml does otherwise, is chosen here and said so in
the files' headers (and in the research log's entries); the variants above close some of it:

- Every fourth of their 199 shots (400 m apart), to make it affordable (--shots-every 1 for
  all); the receivers are all theirs.
- Their frequencies (1.7, 2.5, 3.5 Hz together, then 3.5, 4.7, 7.2 Hz) become two low-pass
  bands with corners at 3.5 and 7.2 Hz, which also hold everything below: our filter has no
  high-pass, and a Ricker holds a third of its 1.7 Hz amplitude at 1 Hz.
- Their damping exp(-gamma (t - t0)) from each trace's first-arrival time t0, with gamma
  1.5, 1, 0.5, 0.1 and 0.033 per second, becomes an exponential mute after one straight line
  for every trace (--onsets: after each trace's first break), with time constants 1/gamma.
  Each band ran in two steps, its dampings first plain, then again with the residuals times
  the offset squared, their equation 10's S_d = exp(gamma t0) |offset|^2 (--twice --gain 2).
- L-BFGS with 5 pairs on vp and vs, as theirs, but preconditioned by the illumination, not
  their pseudo-Hessian's diagonal (--probes), and with no smoothing of the update (--smooth);
  10 iterations a stage, where theirs ran up to 45 or until the misfit fell by less than
  5e-5.
"""
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
PML = 16
H = 25.0
NX, NZ = 801, 187
F0 = 4.0  # Hz: about 0.4 of the peak at 1.7 Hz and 0.35 at 7.2 Hz
SHOT_EVERY = 4
GROUPS = [3.5, 7.2]  # Hz, the bands' corners
DAMPING = [1.5, 1.0, 0.5, 0.1, 0.033]  # per second, the paper's
ITERATIONS = 10

HEADER = """# Brossier, Operto & Virieux (2009), Geophysics 74(6), WCC105: 2D elastic inversion of the
# SEG/EAGE Overthrust with a free surface and offsets to 20 km, replicated (the research log,
# "A long-offset inversion that worked, replicated"). A dip section 20 km along x and 4.675 km
# down at 25 m (make_model.py: y = 10 km, vs = vp / 1.71, density uniform); explosions 25 m
# deep every 400 m (every fourth of their 199, 100 m apart), 198 receivers of vx and vz on the
# surface every 100 m, a 4 Hz Ricker, 20 s (surface waves at about 1.2 km/s cross the 20 km).
# make_configs.py writes this file; what it leaves open or does otherwise is said there.
"""


def grid():
    return f"""[grid]
points = [{NX + 2 * PML}, 1, {NZ + PML}]  # {NX} x {NZ} at {H:g} m, 16-node layers at the sides and bottom
spacing = {H}

[time]
duration = 20.0
dt = 0.00185  # held for truth and start alike: about 0.85 of the limit at 6000 m/s

[boundary]
free_surface = true
pml_width = {PML}
pml_vp_max = 6000.0
pml_sponge = 0.0  # vp/vs is 1.71: the plain damping would reflect the surface waves

[scheme]
order = 8
optimised_for = 5.0  # held for truth and start: vs from 2178 / 1.71 m/s at 2.5 x 4 Hz on 25 m
"""


def survey(every=SHOT_EVERY):
    left = PML * H
    xs = [left + 100.0 + 100.0 * every * i for i in range(199 // every + 1)]
    sources = "\n".join(
        f'[[source]]\nposition = [{x:.1f}, 0.0, 25.0]\nexplosion = 1e9\n'
        f'wavelet = {{ kind = "ricker", frequency = {F0} }}\n'
        for x in xs if x <= left + 19900.0)
    return sources + f"""
[receivers]
components = ["vx", "vz"]

[[receivers.line]]  # 198 on the free surface, every 100 m, midway between their shots
from = [{left + 150.0:.1f}, 0.0, 0.0]
to = [{left + 19850.0:.1f}, 0.0, 0.0]
count = 198
"""


def stages(line, damped, groups=GROUPS, iterations_each=ITERATIONS, gain=None, twice=False,
           onsets=False):
    v, d = line
    out = []
    for corner in groups:
        # Their two steps (Brossier et al. 2009, WCC110): each band's dampings without the
        # gain, then all of them again with it.
        steps = [False, True] if twice else [gain is not None]
        for gamma, gained in [(g, w) for w in steps for g in (DAMPING if damped else [None])]:
            text = f"\n[[inversion.stage]]  # below {corner} Hz"
            if gamma is None:
                text += ", undamped"
                iterations = 2 * ITERATIONS if corner == GROUPS[0] else ITERATIONS
            else:
                after = "each trace's first break" if onsets else "the line"
                text += f", damped by {gamma} per second after {after}"
                iterations = iterations_each
            if twice and gained:
                text += ", with the gain"
            text += f"\nmax_frequency = {corner}\niterations = {iterations}\n"
            if gained:
                text += f"offset_gain = {gain:g}\n"
            if gamma is not None and onsets:
                text += ("\n[[inversion.stage.mute]]\nkeep = \"before\"\nonsets = true\n"
                         f"taper = {1.0 / gamma:.3f}\nshape = \"exponential\"\n")
            elif gamma is not None:
                text += (f"\n[[inversion.stage.mute]]\nkeep = \"before\"\nvelocity = {v:.1f}\n"
                         f"delay = {d:.3f}\ntaper = {1.0 / gamma:.3f}\nshape = \"exponential\"\n")
            out.append(text)
    return "".join(out)


def inversion(line, damped, extra="", observed="observed", **kw):
    return f"""
[inversion]
observed = "../../out/overthrust-elastic/{observed}"  # relative to this file
parameters = ["vp", "vs"]
memory = 5
# Replayed from checkpoints, as on a GPU, so the CPU, the cards and workers on other machines
# all give the same models bit for bit.
reconstruct = false
""" + extra + stages(line, damped, **kw)


def files(directory):
    return f"""
[model.files]
vp = "{directory}/vp.npy"
vs = "{directory}/vs.npy"
rho = "{directory}/rho.npy"
"""


def output(name):
    return f"""
[output]
dir = "out/overthrust-elastic/{name}"
record_every = 4  # 7.4 ms, ten samples a period at 13.5 Hz
"""


def write(name, text):
    with open(os.path.join(here, name), "w") as f:
        f.write(text)
    print("wrote", name)


screen = "--line" in sys.argv and "--name" in sys.argv
if not screen:
    write("true.toml", HEADER + """# The truth, for the observed traces:
#   vibe-rations run --shots examples/overthrust-elastic/true.toml --out out/overthrust-elastic/observed
""" + grid() + files("25m") + "\n" + survey() + output("true"))

if "--line" in sys.argv:
    i = sys.argv.index("--line")
    line = (float(sys.argv[i + 1]), float(sys.argv[i + 2]))
    common = grid() + files("25m-start") + "\n" + survey()

if "--line" in sys.argv and not screen:
    write("start.toml", HEADER + f"""# The replication: from the truth smoothed over 500 m, two bands, each with five stages of
# time damping relaxed from 1.5 to 0.033 per second after the line t = |x| / {line[0]:.0f} m/s
# + {line[1]:.3f} s, fitted to the first breaks (first_breaks.py):
#   vibe-rations invert examples/overthrust-elastic/start.toml
#   python3 examples/overthrust-elastic/scores.py out/overthrust-elastic/start
""" + common + output("start") + inversion(line, True))
    write("start-undamped.toml", HEADER + """# The paper's first control: the same without time damping, which did not converge for them
# ("even at the lowest frequencies", the surface waves taking the gradient).
#   vibe-rations invert examples/overthrust-elastic/start-undamped.toml
""" + common + output("start-undamped") + inversion(line, False))

if screen:
    def option(flag, cast, default=None):
        return cast(sys.argv[sys.argv.index(flag) + 1]) if flag in sys.argv else default

    name = option("--name", str)
    groups = GROUPS[:option("--groups", int, len(GROUPS))]
    iterations = option("--iterations", int, ITERATIONS)
    gain = option("--gain", float)
    probes = option("--probes", int)
    smoothing = option("--smoothing", float, 0.0)
    smooth = option("--smooth", float)
    every = option("--shots-every", int, SHOT_EVERY)
    twice = "--twice" in sys.argv
    onsets = "--onsets" in sys.argv
    if twice and gain is None:
        sys.exit("--twice runs each damping again with the gain: give --gain too")
    said = [f"bands below {', '.join(f'{g:g}' for g in groups)} Hz, {iterations} iterations a stage"]
    extra = ""
    observed = "observed"
    if every != SHOT_EVERY:
        observed = f"observed-every{every}"
        shots = (f"all their shots, 100 m apart" if every == 1
                 else f"one in {every} of their shots, {100 * every} m apart")
        said.append(f"{shots}, the traces from true-every{every}.toml")
        write(f"true-every{every}.toml", HEADER + f"""# The truth with {shots} (make_configs.py --shots-every {every}):
#   vibe-rations run --shots examples/overthrust-elastic/true-every{every}.toml --out out/overthrust-elastic/{observed}
""" + grid() + files("25m") + "\n" + survey(every) + output(f"true-every{every}"))
        common = grid() + files("25m-start") + "\n" + survey(every)
    if gain is not None:
        said.append(f"each trace times (|offset| / 1 km)^{gain:g} "
                    + ("in each damping's second run" if twice else "in every stage"))
    if probes:
        said.append(f"the Gauss-Newton diagonal from {probes} probes smoothed over {smoothing:g} m "
                    "for the illumination")
        extra = (f"# The paper's preconditioner: the Gauss-Newton Hessian's diagonal for vp and vs at "
                 f"each node,\n# estimated at each stage's start, instead of the illumination.\n"
                 f"hessian_probes = {probes}\nhessian_smoothing = {smoothing:g}\n")
    if onsets:
        said.append("each damping from each trace's own first break (onset.npy in the observed "
                    "shots, first_breaks.py --onsets), not from the line")
    if smooth is not None:
        said.append(f"every step smoothed by a Gaussian of {smooth:g} m")
        extra += f"# The paper's smoothing of the update.\nupdate_smoothing = {smooth:g}\n"
    write(f"{name}.toml", HEADER + "# A screen of start.toml's set-up: " + ";\n# ".join(said) + f"""
# (make_configs.py --name {name}):
#   vibe-rations invert examples/overthrust-elastic/{name}.toml
#   python3 examples/overthrust-elastic/scores.py out/overthrust-elastic/{name}
""" + common + output(name) + inversion(line, True, extra, observed, groups=groups,
                                         iterations_each=iterations, gain=gain, twice=twice,
                                         onsets=onsets))
