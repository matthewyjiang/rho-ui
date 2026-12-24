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
    something covers there would be named too."""

    def __init__(self, page, folder):
        self.page, self.folder = page, folder
        self.lost = {}  # What to say, by view and window.
        # The box of each control at the last look at a window of this size.
        # One that still stands there was judged then, and what opened since
        # may cover what scrolls it.
        self.judged = {}

    def reload(self):
        self.page.reload()
        self.judged = {}

    def look(self, view):
        width, height = size = self._size()
        if (view, size) in self.lost:
            return
        lost = self.lost[view, size] = [
            f"{view} at {width} x {height}: {e['label']!r} ({e['path'][-1]}) is out of reach at {e['box']}"
            for e in sorted(self._out_of_reach(), key=lambda e: e["path"])
        ]
        if lost:
            self.page.tab.screenshot(path=self.folder / f"{view}-{width}x{height}.png")

    def check(self):
        if said := "\n".join(line for lines in self.lost.values() for line in lines):
            raise AssertionError(said)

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

    def _out_of_reach(self):
        """The controls past an edge of the window however far it scrolls."""
        width, height = size = self._size()
        judged = self.judged.get(size, {})
        # How far a box is past each edge, and the way to scroll there.
        right = (lambda box: box[2] - width), {"right": FAR}
        left = (lambda box: -box[0]), {"right": -FAR}
        down = (lambda box: box[3] - height), {"down": FAR}
        up = (lambda box: -box[1]), {"down": -FAR}

        def past(edge):
            return {path: e for path, e in self._controls().items() if edge(e["box"]) > BORDER and judged.get(path) != e["box"]}

        looked_at = set(self._still())
        stuck, turned = {}, []
        # The sides at both ends, as a long list draws only what is near.
        for edge, way in [down, right, left, up, right, left]:
            tried = set()
            while out := sorted(past(edge).keys() - tried):
                tried.add(out[0])
                turned.append(self._beside(out[0]))
                self.page.scroll(turned[-1], **way)
                self.page.frame()
                looked_at |= self._still().keys()
            stuck |= past(edge)
        # Back to where lists begin, for the step after this.
        for box in turned:
            self.page.scroll(box, down=-FAR, right=-FAR)
            self.page.frame()
        self.judged[size] = {path: e["box"] for path, e in self._still().items() if path in looked_at}
        return stuck.values()

    def _beside(self, path):
        """The part in the window of what is nearest to `path` in the page,
        which the same thing scrolls if anything does. Of several, the
        largest."""
        def near(e):
            left, top, right, bottom = e["box"]
            return len(os.path.commonprefix([path, tuple(e["path"])])), (right - left) * (bottom - top)

        left, top, right, bottom = max((e for e in self.page.seen()["elements"] if e["visible"]), key=near)["box"]
        width, height = self._size()
        return max(left, 0), max(top, 0), min(right, width), min(bottom, height)
