# Heroku compat entry: parts exec in order into
# the sidecar globals (shared namespace, no imports between
# parts). See README.md for the file layout.
_exec_compat_parts(['internal.py', 'event_filters.py', 'inline.py', 'utils.py', 'surface.py', 'register.py'])
