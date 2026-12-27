// ERTFLIX has no address for a search: the words that follow #/search?kplayer= go into the field of its
// own page. Where the page has changed, nothing happens. Also used by the Android app.
(() => {
    if (window !== top || location.hostname !== 'www.ertflix.gr') return;
    let timer;
    const search = () => {
        clearInterval(timer);
        const term = new URLSearchParams(location.hash.split('?')[1]).get('kplayer');
        if (!term || !location.hash.startsWith('#/search?')) return;
        let left = 80;
        timer = setInterval(() => {
            if (--left < 0) return clearInterval(timer);
            const field = document.querySelector('#searchInput');
            if (!field) return;
            clearInterval(timer);
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, term);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        }, 250);
    };
    // Going from one search to another does not load the page again.
    addEventListener('hashchange', search);
    search();
})();
