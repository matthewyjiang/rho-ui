"""Finds the controls that nobody can bring into a small window."""

import os

# How far a control may stand past the window's edge and still count as in it:
# its own border.
BORDER = 1

# Where a phone's settings keep the page their list opens, out of view.
HIDDEN = {"settings-list", "resizable-panel-1"}

# Further than any view scrolls, in pixels.
FAR = 100_000


class Reach:
    """`look` at each view once it shows, then `check`. The page doesn't say
    what scrolls, so it turns the wheel and looks again: one whose list
    something covers there would be named too.

    `known` has the ids of the controls known to be out of reach, by where, as
    "find at 667 x 149". One that no longer is has to leave the list."""

    def __init__(self, page, folder, known):
        self.page, self.folder, self.known = page, folder, known
        self.lost = {}  # The controls out of reach, by where.
        self.drawn = {}  # The ids of all there were, by where.
        # The box of each control at the last look at a window of this size.
        # One that still stands there was judged then, and what opened since
        # may cover what scrolls it.
        self.judged = {}

    def reload(self):
        self.page.reload()
        self.judged = {}

    def look(self, view):
        width, height = self._size()
        where = f"{view} at {width} x {height}"
        if where in self.lost:
            return
        lost, drawn = self._out_of_reach(self.known.get(where, set()))
        self.lost[where] = sorted(lost, key=lambda e: e["path"])
        self.drawn[where] = {path[-1] for path in drawn}
        if self.lost[where]:
            self.page.tab.screenshot(path=self.folder / f"{view}-{width}x{height}.png")

    def check(self):
        said = []
        for where, lost in self.lost.items():
            known = self.known.get(where, set())
            said += [f"{where}: {e['label']!r} ({e['path'][-1]}) is out of reach at {e['box']}"
                     for e in lost if e["path"][-1] not in known]
            for id in sorted(known - {e["path"][-1] for e in lost}):
                now = "is in reach" if id in self.drawn[where] else "isn't there"
                said.append(f"{where}: {id} {now} now. If that is meant, take it out of KNOWN in test_views.py")
        if said:
            raise AssertionError("\n".join(said))

    def _size(self):
        return tuple(self.page.tab.viewport_size.values())

    def _controls(self):
        """The elements with a label, as every control has, by path. What has
        no size is a list that a page took the place of."""
        def counts(e):
            left, top, right, bottom = e["box"]
            return e["label"] and left < right and top < bottom and not HIDDEN <= set(e["path"])

        return {tuple(e["path"]): e for e in self.page.seen()["elements"] if counts(e)}

    def _still(self):
        return self.page.wait_still("the page to stand still", self._controls)

    def _out_of_reach(self, known):
        """The controls past an edge of the window however far it scrolls, and
        the paths of all it saw. Judges those `known` by id every time."""
        width, height = size = self._size()
        judged = self.judged.get(size, {})
        # How far a box is past each edge, and the way to scroll there.
        right = (lambda box: box[2] - width), {"right": FAR}
        left = (lambda box: -box[0]), {"right": -FAR}
        down = (lambda box: box[3] - height), {"down": FAR}
        up = (lambda box: -box[1]), {"down": -FAR}

        def past(edge):
            return {path: e for path, e in self._controls().items()
                    if edge(e["box"]) > BORDER and (path[-1] in known or judged.get(path) != e["box"])}

        looked_at = set(self._still())
        stuck, turned = {}, []
        # The sides at both ends, as a long list draws only what is near.
        for edge, way in [down, right, left, up, right, left]:
            tried = set()
            while out := sorted(past(edge).keys() - tried):
                tried.add(out[0])
                for spot in [self._beside, self._around]:
                    if out[0] in past(edge):
                        turned.append(spot(out[0]))
                        self.page.scroll(turned[-1], **way)
                        self.page.frame()
                        looked_at |= self._still().keys()
            stuck |= past(edge)
        # Back to where lists begin, for the step after this.
        for box in turned:
            self.page.scroll(box, down=-FAR, right=-FAR)
            self.page.frame()
        self.judged[size] = {path: e["box"] for path, e in self._still().items() if path in looked_at}
        return stuck.values(), looked_at

    def _beside(self, path):
        """The part in the window of what is nearest to `path` in the page,
        which the same thing scrolls if anything does. Of several, the
        largest."""
        def near(e):
            left, top, right, bottom = e["box"]
            return len(os.path.commonprefix([path, tuple(e["path"])])), (right - left) * (bottom - top)

        return self._in_window(max((e for e in self.page.seen()["elements"] if e["visible"]), key=near))

    def _around(self, path):
        """The part in the window of the innermost element that `path` stands
        in. For where `_beside` finds one that a dialog cuts off: the middle of
        what is left of it in the window may be below the dialog."""
        def holds(e):
            return e["visible"] and len(e["path"]) < len(path) and tuple(e["path"]) == path[:len(e["path"])]

        around = filter(holds, self.page.seen()["elements"])
        return self._in_window(max(around, key=lambda e: len(e["path"]), default={"box": (0, 0, *self._size())}))

    def _in_window(self, element):
        left, top, right, bottom = element["box"]
        width, height = self._size()
        return max(left, 0), max(top, 0), min(right, width), min(bottom, height)
