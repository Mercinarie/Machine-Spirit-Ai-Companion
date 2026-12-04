"""The line protocol (plan section 2.4), end to end against the real service process with
the fake audio device. Each test starts the service the way the Rust core will."""

import re

import numpy as np
import pytest

import speechgen as g
from serviceproc import ServiceProc


def words(text: str) -> list[str]:
    return re.findall(r"[a-z0-9']+", text.lower())


def overlap(said: str, heard: str) -> float:
    a, b = words(said), set(words(heard))
    return sum(w in b for w in a) / len(a)


@pytest.fixture(scope="module")
def command_wav(tmp_path_factory, speech):
    audio = g.pad(g.say16k("Please open the build report.", "am_michael"), 0.5, 0.2)
    return g.write_wav(tmp_path_factory.mktemp("mic") / "command.wav", audio)


@pytest.fixture(scope="module")
def wake_wav(tmp_path_factory, speech):
    audio = np.concatenate([
        g.pad(g.say16k("Machine Spirit.", "am_michael"), 1.0, 0.4),
        g.say16k("Please open the build report.", "am_michael"),
    ])
    return g.write_wav(tmp_path_factory.mktemp("mic") / "wake.wav", audio)


def test_ready_is_first_and_describes_the_service():
    with ServiceProc() as s:
        e = s.next()
        assert e["evt"] == "ready"
        assert e["version"] == 1
        assert e["voice"] == "magos-deep-3"  # the default voice
        assert set(e["voices"]) == {"cogitator", "magos", "servitor",
                                    "magos-deep-1", "magos-deep-2", "magos-deep-3", "magos-deep-4"}
        assert e["missing"] == []
        assert isinstance(e["pid"], int)


def test_speak_emits_start_levels_end_in_order():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "0"}) as s:
        s.wait_for("ready")
        s.send(cmd="speak", id="u1", text="The rite is complete. The Machine Spirit is pleased.")
        evts = []
        while True:
            e = s.next(skip_levels=False)
            evts.append(e)
            if e["evt"] == "speak_end":
                break
        kinds = [e["evt"] for e in evts]
        assert kinds[0] == "speak_start" and evts[0]["id"] == "u1"
        assert evts[-1] == {"evt": "speak_end", "id": "u1"}
        levels = [e["rms"] for e in evts if e["evt"] == "level"]
        assert set(kinds) == {"speak_start", "level", "speak_end"}
        # about 30 level events per second of sound (the line is roughly 3-4 s long)
        assert 60 <= len(levels) <= 200
        assert all(0.0 <= v <= 1.0 for v in levels)
        assert max(levels) > 0.3
        assert levels[-1] == 0.0


def test_voice_can_be_chosen_per_line_and_at_start():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "0"}, args=["--voice", "magos"]) as s:
        assert s.wait_for("ready")["voice"] == "magos"
        s.send(cmd="speak", id="v1", text="Praise the Omnissiah.", voice="servitor")
        s.wait_for("speak_start", id="v1")
        s.wait_for("speak_end", id="v1")


def test_stop_cuts_the_current_line_and_drops_the_queue():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "1"}) as s:  # real-time playback
        s.wait_for("ready")
        long = "This is a long line that keeps going. " * 6
        s.send(cmd="speak", id="a", text=long)
        s.send(cmd="speak", id="b", text="Queued line.")
        s.wait_for("speak_start", id="a")
        s.send(cmd="stop")
        assert s.wait_for("speak_end", timeout=5) == {"evt": "speak_end", "id": "a"}
        assert s.wait_for("speak_end", timeout=5) == {"evt": "speak_end", "id": "b"}
        assert not any(e["evt"] == "speak_start" and e.get("id") == "b" for e in s.all)


def test_queued_lines_play_in_order():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "0"}) as s:
        s.wait_for("ready")
        for i in range(3):
            s.send(cmd="speak", id=f"q{i}", text=f"Line number {i + 1}.")
        order = [s.wait_for("speak_end")["id"] for _ in range(3)]
        assert order == ["q0", "q1", "q2"]


def test_bad_lines_give_errors_and_the_service_keeps_going():
    with ServiceProc() as s:
        s.wait_for("ready")
        s.send_raw("this is not json")
        assert s.next()["code"] == "bad_command"
        s.send_raw("[1, 2]")
        assert s.next()["code"] == "bad_command"
        s.send(cmd="dance")
        assert s.next() == {"evt": "error", "code": "unknown_command", "detail": "dance"}
        s.send(cmd="speak", text="no id")
        assert s.next()["code"] == "bad_command"
        s.send(cmd="listen_start", end="sometimes")
        assert s.next()["code"] == "bad_command"
        s.send(cmd="speak", id="ok", text="Still here.")
        s.wait_for("speak_end", id="ok")


def test_unicode_text_is_spoken_and_ids_round_trip():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "0"}) as s:
        s.wait_for("ready")
        s.send(cmd="speak", id="ü-1 “quoted”", text="Café résumé — done.")
        assert s.wait_for("speak_end")["id"] == "ü-1 “quoted”"


def test_no_output_device_reports_error_and_still_ends_the_line():
    with ServiceProc({"MS_VOICE_FAKE_NO_OUTPUT": "1"}) as s:
        s.wait_for("ready")
        s.send(cmd="speak", id="x", text="Hello.")
        e = s.next()
        assert e["evt"] == "error" and e["code"] == "no_output" and e["id"] == "x"
        assert s.next() == {"evt": "speak_end", "id": "x"}


def test_hotkey_listen_manual(command_wav):
    with ServiceProc({"MS_VOICE_FAKE_MIC": str(command_wav), "MS_VOICE_FAKE_SPEED": "1"}) as s:
        s.wait_for("ready")
        s.send(cmd="listen_start", end="manual")
        assert s.next() == {"evt": "listening", "on": True}
        import time

        time.sleep(3.0)  # the key is held while the fake microphone plays the sentence
        s.send(cmd="listen_stop")
        assert s.next() == {"evt": "listening", "on": False}
        heard = s.wait_for("heard", timeout=60)
        assert heard["final"] is True
        assert overlap("Please open the build report.", heard["text"]) >= 0.8, heard


def test_listen_until_silence_ends_by_itself(command_wav):
    with ServiceProc({"MS_VOICE_FAKE_MIC": str(command_wav), "MS_VOICE_FAKE_SPEED": "2"}) as s:
        s.wait_for("ready")
        s.send(cmd="listen_start", end="silence")
        assert s.next() == {"evt": "listening", "on": True}
        assert s.next(timeout=20) == {"evt": "listening", "on": False}
        heard = s.wait_for("heard", timeout=60)
        assert overlap("Please open the build report.", heard["text"]) >= 0.8, heard


def test_listen_with_nobody_speaking_hears_nothing():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "4"}) as s:  # fake mic gives only silence
        s.wait_for("ready")
        s.send(cmd="listen_start", end="silence")
        assert s.next() == {"evt": "listening", "on": True}
        assert s.next(timeout=20) == {"evt": "listening", "on": False}
        assert s.next(timeout=30) == {"evt": "heard", "text": "", "final": True}


def test_no_microphone():
    with ServiceProc({"MS_VOICE_FAKE_NO_MIC": "1"}) as s:
        s.wait_for("ready")
        s.send(cmd="listen_start", end="manual")
        e = s.next()
        assert e["evt"] == "error" and e["code"] == "no_mic"
        s.send(cmd="wake", on=True)
        e = s.next()
        assert e["evt"] == "error" and e["code"] == "no_mic"


def test_wake_word_then_command(wake_wav):
    with ServiceProc({"MS_VOICE_FAKE_MIC": str(wake_wav), "MS_VOICE_FAKE_SPEED": "1"}) as s:
        s.wait_for("ready")
        s.send(cmd="wake", on=True)
        assert s.next(timeout=20) == {"evt": "wake"}
        assert s.next() == {"evt": "listening", "on": True}
        assert s.next(timeout=20) == {"evt": "listening", "on": False}
        heard = s.wait_for("heard", timeout=60)
        assert overlap("Please open the build report.", heard["text"]) >= 0.8, heard


def test_wake_spotter_is_deaf_while_speaking(wake_wav):
    # The fake microphone says "Machine Spirit" while the service is talking: no wake.
    with ServiceProc({"MS_VOICE_FAKE_MIC": str(wake_wav), "MS_VOICE_FAKE_SPEED": "1"}) as s:
        s.wait_for("ready")
        s.send(cmd="speak", id="long", text="This line is long enough to cover the whole recording. " * 3)
        s.wait_for("speak_start", id="long")
        s.send(cmd="wake", on=True)
        s.wait_for("speak_end", id="long", timeout=60)
        import time

        time.sleep(1.0)
        assert not any(e["evt"] == "wake" for e in s.all)


def test_shutdown_exits_cleanly():
    s = ServiceProc()
    s.wait_for("ready")
    s.send(cmd="wake", on=True)
    s.send(cmd="shutdown")
    assert s.proc.wait(timeout=15) == 0


def test_closing_stdin_stops_the_service():
    s = ServiceProc()
    s.wait_for("ready")
    s.proc.stdin.close()
    assert s.proc.wait(timeout=15) == 0


def test_missing_models_are_reported(tmp_path):
    with ServiceProc({"MS_VOICE_MODELS": str(tmp_path)}) as s:
        ready = s.next()
        assert ready["evt"] == "ready"
        assert ready["missing"] == ["stt", "tts", "vad", "wake"]
        errs = [s.next() for _ in range(4)]
        assert all(e["evt"] == "error" and e["code"] == "model_missing" for e in errs)
        s.send(cmd="speak", id="m", text="Hello.")
        assert s.next()["code"] == "model_missing"
        assert s.next() == {"evt": "speak_end", "id": "m"}
        s.send(cmd="listen_start", end="manual")
        assert s.next()["code"] == "model_missing"
        s.send(cmd="wake", on=True)
        assert s.next()["code"] == "model_missing"


def test_stdout_carries_only_protocol_lines():
    with ServiceProc({"MS_VOICE_FAKE_SPEED": "0"}) as s:
        s.wait_for("ready")
        s.send(cmd="speak", id="p", text="Testing the vox.")
        s.wait_for("speak_end", id="p")
    # _read_out already json-parsed every line; check the bytes are plain ASCII lines too
    assert s.raw_stdout and all(line.endswith(b"\n") and line.isascii() for line in s.raw_stdout)
