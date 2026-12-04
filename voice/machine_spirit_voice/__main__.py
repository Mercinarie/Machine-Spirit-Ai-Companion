import os
import sys

from .service import main

if __name__ == "__main__":
    code = main()
    sys.stderr.flush()
    # Native audio and model threads can keep the interpreter alive; the service is done.
    os._exit(code)
