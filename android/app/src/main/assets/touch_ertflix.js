// ERTFLIX shows only a request for a bigger window on touch screens up to 1366 wide, and on all below 1024.
// Its page for computers works with touch too, so it gets the room of a computer and is told of a mouse.
(() => {
    if (window !== top || location.hostname !== 'www.ertflix.gr') return;
    const ask = window.matchMedia;
    window.matchMedia = (query) => ask.call(window, /^\(pointer: ?coarse\)$/.test(query) ? 'not all' : query);

    const fit = () => {
        const meta = document.querySelector('meta[name=viewport]');
        const content = 'width=' + Math.max(1024, screen.width);
        if (meta && meta.content !== content) meta.content = content;
        return !!meta;
    };
    const wait = new MutationObserver(() => fit() && wait.disconnect());
    if (!fit()) wait.observe(document, { childList: true, subtree: true });
    screen.orientation?.addEventListener('change', fit);

    // Its player hides the buttons a while after the mouse has moved, but a click calls that off until the
    // next move. A finger never moves without touching, so the move is added here.
    const move = () => setTimeout(() =>
        document.querySelector('app-video-controls')?.dispatchEvent(new MouseEvent('mousemove')));
    for (const what of ['click', 'input', 'play']) document.addEventListener(what, move, true);
})();
