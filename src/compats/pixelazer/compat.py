# Pixelazer compat: pixelazer.loader/utils/security/validators/types/inline.
def register_pixelazer_compat(shared):
    _register_top_package("pixelazer", shared)
    _make_module("pixelazer.libraries", package=True, stub=True)
