"""Own a subprocess across setup failures and catchable cancellation signals."""
from contextlib import contextmanager
import signal
import subprocess


@contextmanager
def owned_process(*args, **kwargs):
    process = None
    pending = set()
    signals = (signal.SIGTERM, signal.SIGINT)
    previous = {sig: signal.getsignal(sig) for sig in signals}
    try:
        for sig in signals:
            signal.signal(sig, lambda number, frame: pending.add(number))
        process = subprocess.Popen(*args, **kwargs)
        for sig, handler in previous.items():
            signal.signal(sig, handler)
        if pending:
            raise KeyboardInterrupt("cancelled during worker startup")
        yield process
    finally:
        for sig in signals:
            signal.signal(sig, lambda number, frame: pending.add(number))
        try:
            if process is not None:
                if process.poll() is None:
                    process.kill()
                process.wait(timeout=2)
                for pipe in (process.stdin, process.stdout, process.stderr):
                    if pipe is not None and not pipe.closed:
                        pipe.close()
        finally:
            for sig, handler in previous.items():
                signal.signal(sig, handler)
        if pending:
            raise KeyboardInterrupt("supervisor terminated")
