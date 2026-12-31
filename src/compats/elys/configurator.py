# Elys configurator / qr / mcub_compat facades.

def _configurator_attrs():
    def tty_print(text, tty):
        print(text if tty else re.sub(
            r"\033\[[0-9;]*m", "", str(text)), flush=True)

    def tty_input(text, tty, prefix="> "):
        tty_print(text, tty)
        return input(prefix)

    return {
        "tty_print": tty_print, "tty_input": tty_input,
        "api_config": _honest_raiser(
            "elys.configurator.api_config",
            "kernel config is Rust-owned; sidecar stdin is the "
            "protocol channel"),
    }


def _qr_attrs():
    class DataOverflowError(Exception):
        pass

    class QRCode:
        def __init__(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.qr.QRCode is not implemented in RCUB compat "
                "(QR login is Rust-owned)")

    return {"QRCode": QRCode, "DataOverflowError": DataOverflowError}


def _mcub_compat_attrs():
    """MCUB modules are native in RCUB, so the elys-side adapter
    is inert: prepare() declines, diagnostics() says why."""
    async def finalize(context, module):
        raise NotImplementedError(
            "elys.mcub_compat.finalize is not implemented in RCUB "
            "compat (MCUB modules load natively)")

    async def handle_chosen_inline(inline_manager, update, query):
        return False

    return {
        "prepare": lambda module, source, modules: None,
        "finalize": finalize,
        "handle_chosen_inline": handle_chosen_inline,
        "diagnostics": lambda: {
            "native": True,
            "note": "MCUB modules load natively in RCUB; the "
                    "elys mcub_compat adapter is inert"},
    }
