# ------------------------------------------------------------------
# pointers: NestedPointer*/PointerTuple/middleware classes
# ------------------------------------------------------------------

def _pointer_classes():
    def _wrap(value, save):
        if isinstance(value, (NestedPointerDict, NestedPointerList)):
            return value
        if isinstance(value, dict):
            return NestedPointerDict(value, save)
        if isinstance(value, list):
            return NestedPointerList(value, save)
        return value

    class NestedPointerDict(dict):
        """Nested dict view whose mutations persist through save."""
        def __init__(self, data, save):
            self._data = data
            self._save = save

        def __getitem__(self, key):
            return _wrap(self._data[key], self._save)

        def __setitem__(self, key, value):
            self._data[key] = value
            self._save()

        def __delitem__(self, key):
            del self._data[key]
            self._save()

        def __contains__(self, key):
            return key in self._data

        def __iter__(self):
            return iter(self._data)

        def __len__(self):
            return len(self._data)

        def __repr__(self):
            return repr(self._data)

        def __eq__(self, other):
            return self._data == (
                other._data if isinstance(other, NestedPointerDict)
                else other)

        def get(self, key, default=None):
            return _wrap(self._data[key], self._save) \
                if key in self._data else default

        def setdefault(self, key, default=None):
            existed = key in self._data
            value = self._data.setdefault(key, default)
            if not existed:
                self._save()
            return _wrap(value, self._save)

        def pop(self, key, *args):
            value = self._data.pop(key, *args)
            self._save()
            return value

        def popitem(self):
            value = self._data.popitem()
            self._save()
            return value

        def update(self, *args, **kwargs):
            self._data.update(*args, **kwargs)
            self._save()

        def clear(self):
            self._data.clear()
            self._save()

        def keys(self):
            return self._data.keys()

        def values(self):
            return (_wrap(v, self._save)
                    for v in self._data.values())

        def items(self):
            return ((k, _wrap(v, self._save))
                    for k, v in self._data.items())

        def copy(self):
            return dict(self._data)

    class NestedPointerList(list):
        def __init__(self, data, save):
            self._data = data
            self._save = save

        def __getitem__(self, index):
            value = self._data[index]
            if isinstance(index, slice):
                return [_wrap(v, self._save) for v in value]
            return _wrap(value, self._save)

        def __setitem__(self, index, value):
            self._data[index] = value
            self._save()

        def __delitem__(self, index):
            del self._data[index]
            self._save()

        def __iter__(self):
            return (_wrap(v, self._save) for v in self._data)

        def __len__(self):
            return len(self._data)

        def __contains__(self, item):
            return item in self._data

        def __repr__(self):
            return repr(self._data)

        def __eq__(self, other):
            return self._data == (
                other._data if isinstance(other, NestedPointerList)
                else other)

        def append(self, value):
            self._data.append(value)
            self._save()

        def extend(self, values):
            self._data.extend(values)
            self._save()

        def insert(self, index, value):
            self._data.insert(index, value)
            self._save()

        def remove(self, value):
            self._data.remove(value)
            self._save()

        def pop(self, index=-1):
            value = self._data.pop(index)
            self._save()
            return value

        def clear(self):
            self._data.clear()
            self._save()

        def sort(self, *args, **kwargs):
            self._data.sort(*args, **kwargs)
            self._save()

        def reverse(self):
            self._data.reverse()
            self._save()

        def copy(self):
            return list(self._data)

    class PointerTuple(tuple):
        """Tuple pointer: immutable view over the stored list."""
        def __new__(cls, setter, initial=None):
            return super().__new__(cls, tuple(initial or ()))

        def __init__(self, setter, initial=None):
            self._setter = setter

        @property
        def data(self):
            return tuple(self)

        def totuple(self):
            return tuple(self)

    class BaseSerializingMiddlewareDict:
        def __init__(self, pointer):
            self._pointer = pointer

        def serialize(self, item):
            raise NotImplementedError

        def deserialize(self, item):
            raise NotImplementedError

        def __getitem__(self, key):
            return self.deserialize(self._pointer[key])

        def __setitem__(self, key, value):
            self._pointer[key] = self.serialize(value)

        def __delitem__(self, key):
            del self._pointer[key]

        def __iter__(self):
            for key, value in self._pointer.items():
                yield (key, self.deserialize(value))

        def __len__(self):
            return len(self._pointer)

        def __contains__(self, item):
            return item in self._pointer

        def __str__(self):
            return "%s(%s)" % (self.__class__.__name__, self._pointer)

        __repr__ = __str__

        def pop(self, key):
            return self.deserialize(self._pointer.pop(key))

        def popitem(self):
            return self.deserialize(self._pointer.popitem())

        def get(self, key, default=None):
            return self.deserialize(self._pointer[key]) \
                if key in self._pointer else default

        def setdefault(self, key, default=None):
            return self.deserialize(self._pointer.setdefault(
                key, self.serialize(default)))

        def clear(self):
            self._pointer.clear()

        def todict(self):
            return {key: self.deserialize(value)
                    for key, value in self._pointer.data.items()}

        def keys(self):
            return self._pointer.keys()

        def values(self):
            return (self.deserialize(value)
                    for value in self._pointer.values())

    class BaseSerializingMiddlewareList:
        def __init__(self, pointer):
            self._pointer = pointer

        def serialize(self, item):
            raise NotImplementedError

        def deserialize(self, item):
            raise NotImplementedError

        def remove(self, item):
            self._pointer.remove(self.serialize(item))

        def pop(self, index):
            return self.deserialize(self._pointer.pop(index))

        def insert(self, index, item):
            self._pointer.insert(index, self.serialize(item))

        def append(self, item):
            self._pointer.append(self.serialize(item))

        def extend(self, items):
            self._pointer.extend(
                [self.serialize(item) for item in items])

        def __getitem__(self, key):
            return self.deserialize(self._pointer[key])

        def __setitem__(self, key, value):
            self._pointer[key] = self.serialize(value)

        def __delitem__(self, key):
            del self._pointer[key]

        def __iter__(self):
            return (self.deserialize(item) for item in self._pointer)

        def __len__(self):
            return len(self._pointer)

        def __contains__(self, item):
            return self.serialize(item) in self._pointer

        def __reversed__(self):
            return (self.deserialize(item)
                    for item in reversed(self._pointer))

        def __str__(self):
            return "%s(%s)" % (self.__class__.__name__, self._pointer)

        __repr__ = __str__

        def tolist(self):
            return [self.deserialize(item)
                    for item in self._pointer.data]

    class NamedTupleMiddlewareList(BaseSerializingMiddlewareList):
        def __init__(self, pointer, item_type):
            super().__init__(pointer)
            self._item_type = item_type

        def serialize(self, item):
            return item._asdict()

        def deserialize(self, item):
            return self._item_type(**item)

    class NamedTupleMiddlewareDict(BaseSerializingMiddlewareDict):
        def __init__(self, pointer, item_type):
            super().__init__(pointer)
            self._item_type = item_type

        def serialize(self, item):
            return item._asdict()

        def deserialize(self, item):
            return self._item_type(**item)

    return {
        "PointerDict": PointerDict, "PointerList": PointerList,
        "PointerTuple": PointerTuple,
        "NestedPointerDict": NestedPointerDict,
        "NestedPointerList": NestedPointerList,
        "BaseSerializingMiddlewareDict":
            BaseSerializingMiddlewareDict,
        "BaseSerializingMiddlewareList":
            BaseSerializingMiddlewareList,
        "NamedTupleMiddlewareDict": NamedTupleMiddlewareDict,
        "NamedTupleMiddlewareList": NamedTupleMiddlewareList,
    }
