# SPDX-License-Identifier: MPL-2.0
"""Independently demux and decode both tracks of the Rust export fixture."""
import sys
import av

with av.open(sys.argv[1]) as movie:
    video, = movie.streams.video
    audio, = movie.streams.audio
    assert video.codec_context.name == "mjpeg"
    assert audio.codec_context.name == "pcm_s16le"
    assert video.duration * video.time_base * 1000 == 700
    assert audio.duration * audio.time_base * 1000 == 700
    decoded = list(movie.decode(video=0))
    assert len(decoded) > 3
    assert all((frame.width, frame.height) == (160, 90) for frame in decoded)

with av.open(sys.argv[1]) as movie:
    assert sum(frame.samples for frame in movie.decode(audio=0)) == 11200
