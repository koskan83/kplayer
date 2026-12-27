// The same as SEARCH_DISNEY in crates/kplayer-desktop/src/web.rs: types the words into the page of Disney+.
(() => {
    const term = new URLSearchParams(location.search).get('kplayer');
    if (!term || window !== top || location.hostname !== 'www.disneyplus.com') return;
    let left = 80, pressed = false;
    const timer = setInterval(() => {
        if (--left < 0) return clearInterval(timer);
        const there = location.pathname.includes('/search');
        const field = document.querySelector(there ? 'input' : 'input[type=search], input[role=searchbox]');
        if (field) {
            clearInterval(timer);
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, term);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        } else if (!pressed) {
            const link = document.querySelector('a[href*="/search"]');
            if (link) { pressed = true; link.click(); }
        }
    }, 250);
})();
