# ------------------------------------------------------------------
# known elys tree facades (no silent stubs)
# ------------------------------------------------------------------

def _honest_raiser(qualified_name, reason):
    def raiser(*args, **kwargs):
        raise NotImplementedError(
            "%s is not implemented in RCUB compat (%s)"
            % (qualified_name, reason))
    return raiser


def _internal_attrs():
    async def fw_protect():
        await asyncio.sleep(random.randint(1000, 2000) / 1000)

    def restart(*args, **kwargs):
        raise NotImplementedError(
            "elys._internal.restart is not implemented in RCUB "
            "compat (kernel restart is Rust-owned; use .restart)")

    def die(*args, **kwargs):
        raise NotImplementedError(
            "elys._internal.die is not implemented in RCUB compat "
            "(kernel lifecycle is Rust-owned)")

    def print_banner(banner):
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        for candidate in (os.path.join(base, "assets", str(banner)),
                          os.path.join(base, str(banner))):
            if os.path.isfile(candidate):
                with open(candidate, encoding="utf-8") as handle:
                    print(handle.read())
                return
        print(str(banner))

    return {
        "restart": restart, "die": die, "fw_protect": fw_protect,
        "print_banner": print_banner,
        "get_startup_callback": _honest_raiser(
            "elys._internal.get_startup_callback",
            "kernel lifecycle is Rust-owned"),
    }
