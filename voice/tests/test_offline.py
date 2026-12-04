"""Nothing goes online: with every socket blocked, the models load, speak and transcribe.

Runs in a child process so the block cannot leak into other tests, and so the models
are loaded from scratch while blocked.
"""

import json
import subprocess
import sys
import textwrap

import speechgen as g
from serviceproc import VOICE_DIR, ServiceProc
from test_protocol import overlap

BLOCKED_IMPORT = "import sys; sys.path[:0] = ['tests', '.']; import nonet; nonet.install(); "


def test_models_load_and_run_with_sockets_blocked(speech, transcriber, tmp_path):
    # Make the test speech now (sockets open, cached), then do the real work blocked.
    wav = g.write_wav(tmp_path / "said.wav", g.pad(g.say16k("Please open the build report.", "am_michael")))
    code = BLOCKED_IMPORT + textwrap.dedent(f"""
        import json, socket, soundfile as sf
        from machine_spirit_voice.paths import model_paths
        from machine_spirit_voice.tts import Speech
        from machine_spirit_voice.stt import Transcriber
        from machine_spirit_voice.wake import WakeSpotter, count_hits
        try:
            socket.create_connection(("example.com", 80))
            raise SystemExit("the block is not working")
        except nonet.NetworkBlocked:
            nonet.attempts.clear()
        p = model_paths()
        spoken = Speech(p).render("The rite is complete.", "cogitator")
        audio, sr = sf.read(r"{wav}", dtype="float32")
        heard = Transcriber(p).transcribe(audio)
        wake = WakeSpotter(p)
        print(json.dumps({{"spoken": len(spoken), "heard": heard, "attempts": nonet.attempts}}))
    """)
    out = subprocess.run([sys.executable, "-c", code], cwd=VOICE_DIR, capture_output=True, text=True, timeout=300)
    assert out.returncode == 0, out.stderr[-2000:]
    result = json.loads(out.stdout.strip().splitlines()[-1])
    assert result["attempts"] == []
    assert result["spoken"] > 24000 * 0.5
    assert overlap("Please open the build report.", result["heard"]) >= 0.8


def test_service_works_with_sockets_blocked(speech, tmp_path):
    wav = g.write_wav(tmp_path / "cmd.wav", g.pad(g.say16k("Please open the build report.", "am_michael"), 0.5, 0.2))
    main = BLOCKED_IMPORT + (
        "import os; from machine_spirit_voice.service import main; c = main(); "
        "sys.stderr.write('NET-ATTEMPTS %r\\n' % nonet.attempts); sys.stderr.flush(); os._exit(c)"
    )
    env = {"MS_VOICE_FAKE_MIC": str(wav), "MS_VOICE_FAKE_SPEED": "2"}
    with ServiceProc(env, python_args=["-c", main]) as s:
        s.wait_for("ready", timeout=60)
        s.send(cmd="speak", id="n1", text="The rite is complete.")
        s.wait_for("speak_start", id="n1")
        s.wait_for("speak_end", id="n1")
        s.send(cmd="wake", on=True)
        s.send(cmd="wake", on=False)
        s.send(cmd="listen_start", end="silence")
        heard = s.wait_for("heard", timeout=90)
        assert overlap("Please open the build report.", heard["text"]) >= 0.8, heard
    assert s.proc.returncode == 0
    assert "NET-ATTEMPTS []" in "".join(s.stderr), "".join(s.stderr)[-2000:]
