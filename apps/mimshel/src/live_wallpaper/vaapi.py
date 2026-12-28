"""Optional GStreamer worker. Only commands and progress cross the socket."""
import os
import select
import sys
import time

import gi

gi.require_version("Gst", "1.0")
gi.require_version("GstVideo", "1.0")
from gi.repository import Gst, GstVideo

Gst.init(None)
_, path, device, xid, width, height, fps = sys.argv
width, height, fps = int(width), int(height), int(fps)
container = "matroskademux" if path.lower().endswith((".mkv", ".webm")) else "qtdemux"
# Explicit local source and demuxer. No URI handlers, playlists or autoplugging.
pipeline = Gst.parse_launch(f"filesrc name=source ! {container} name=demux")
pipeline.get_by_name("source").set_property("location", path)
sink = None
first_time = 0


def align_first_frame(pad, info):
    # Match the first actual video timestamp to the current clock once.
    # Subsequent frames use the sink clock without calling Python.
    global first_time
    event = pad.get_sticky_event(Gst.EventType.SEGMENT, 0)
    pts = info.get_buffer().pts
    if event and pts != Gst.CLOCK_TIME_NONE:
        segment = event.parse_segment()
        if segment.format == Gst.Format.TIME:
            delay = segment.to_running_time(Gst.Format.TIME, pts)
            if delay != Gst.CLOCK_TIME_NONE:
                first_time = delay
                now = sink.get_current_running_time()
                start = 0 if now == Gst.CLOCK_TIME_NONE else now
                sink.set_property("ts-offset", start - delay)
    return Gst.PadProbeReturn.REMOVE


def connect_video(_demux, pad):
    global sink
    if sink is not None:
        return
    caps = pad.get_current_caps()
    mime = caps.get_structure(0).get_name() if caps else ""
    codec = {"video/x-h264": "h264", "video/x-h265": "h265",
             "video/x-vp9": "vp9", "video/x-av1": "av1"}.get(mime)
    if not codec:
        return
    # Crop metadata is consumed by the VA postprocessor. Never negotiate
    # a system-memory fallback for either the decoded or the scaled frames.
    video = Gst.parse_bin_from_description(
        f"{codec}parse ! va{codec}dec name=decoder ! video/x-raw(memory:VAMemory) ! "
        f"videorate drop-only=true max-rate={fps} ! "
        f"aspectratiocrop aspect-ratio={width}/{height} ! vapostproc add-borders=false ! "
        f"video/x-raw(memory:DMABuf),format=DMA_DRM,width={width},height={height},"
        "pixel-aspect-ratio=1/1 ! glimagesink name=screen sync=true "
        "force-aspect-ratio=false handle-events=false", True)
    screen = video.get_by_name("screen")
    GstVideo.VideoOverlay.set_window_handle(screen, int(xid))
    sink = screen.iterate_sinks().next()[1]
    screen.get_static_pad("sink").add_probe(Gst.PadProbeType.BUFFER, align_first_frame)
    pipeline.add(video)
    if pad.link(video.get_static_pad("sink")) != Gst.PadLinkReturn.OK:
        raise RuntimeError("Could not link local video")
    video.sync_state_with_parent()


def run():
    pipeline.get_by_name("demux").connect("pad-added", connect_video)
    bus = pipeline.get_bus()
    pollfd = bus.get_pollfd().fd
    pipeline.set_state(Gst.State.PLAYING)
    playing = True
    previous = 0
    check = 0
    while True:
        now = time.monotonic()
        if playing and now >= check:
            if sink is not None:
                count = sink.get_property("stats").get_value("rendered")
                if count and count != previous:
                    decoder = pipeline.get_by_name("decoder")
                    if decoder.get_property("device-path") != device:
                        return
                    os.write(0, b"+")
                    previous = count
            check = now + (0.5 if previous else 0.01)
        # GStreamer handles the frames, scheduling and GL swaps itself.
        ready, _, _ = select.select([0, pollfd], [], [], max(0, check - now) if playing else None)
        if 0 in ready:
            command = os.read(0, 256)
            if not command:
                return
            playing = command.endswith(b"1")
            pipeline.set_state(Gst.State.PLAYING if playing else Gst.State.PAUSED)
        if pollfd in ready:
            while (message := bus.pop()) is not None:
                if message.type == Gst.MessageType.ERROR:
                    raise RuntimeError(message.parse_error())
                if message.type == Gst.MessageType.EOS:
                    # A flushing seek resets the clock to zero. Decoder startup
                    # time only belongs to the first cycle.
                    if sink is not None:
                        sink.set_property("ts-offset", -first_time)
                    if not pipeline.seek_simple(Gst.Format.TIME, Gst.SeekFlags.FLUSH, 0):
                        return
                    previous = 0


try:
    run()
finally:
    pipeline.set_state(Gst.State.NULL)
