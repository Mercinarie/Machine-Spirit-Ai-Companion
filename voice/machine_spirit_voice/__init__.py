"""Machine Spirit voice service: speech out, speech in and the wake word, all on the local PC.

Importing this package switches the Hugging Face libraries to offline mode before any
of them is imported, so nothing can reach the network by accident.
"""

import os

os.environ.setdefault("HF_HUB_OFFLINE", "1")
os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")
os.environ.setdefault("DO_NOT_TRACK", "1")

PROTOCOL_VERSION = 1
