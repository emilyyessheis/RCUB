# FTG (Friendly Telegram) compat entry: parts exec in order
# into the sidecar globals (shared namespace, no imports
# between parts). See README.md for the file layout.
_exec_compat_parts(['types.py', 'config.py', 'strings.py', 'security.py', 'database.py', 'utils.py', 'inline.py', 'module.py', 'loader.py', 'translations.py', 'compat_layers.py', 'register.py'])
