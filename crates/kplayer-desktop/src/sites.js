// Runs in the pages of the sites; see web.rs. Says whether the user is signed in ('in' or 'out') and,
// with `find`, reads what the site has found: '{"items": [{title, about, url, image}]}'.
// Where a page has changed and nothing here fits any more, nothing is said.
// `anyone`: also reads it when nobody is signed in, where a site shows it to everyone.
(find, anyone = false) => {
    if (window !== top) return;
    const host = location.hostname, asked = new URLSearchParams(location.search).get('kplayer');
    const say = (what) => window.ipc.postMessage(what);
    const all = (selector) => [...document.querySelectorAll(selector)];

    // Every value called `name` inside `data`.
    const named = (data, name, found = []) => {
        if (data && typeof data === 'object') {
            for (const [key, value] of Object.entries(data)) {
                if (key === name) found.push(value);
                else named(value, name, found);
            }
        }
        return found;
    };
    const words = (text) => text?.simpleText ?? text?.runs?.map((r) => r.text).join('') ?? '';
    // Links around a picture.
    const cards = (selector) => all(selector).map((a) => {
        const image = a.querySelector('img');
        return {
            title: a.title || a.getAttribute('aria-label') || image?.alt || a.innerText,
            url: a.href,
            image: image?.currentSrc || image?.src,
        };
    });

    // signedIn: true, false, or undefined while it cannot be told.
    // items: undefined while this is not the page with the results.
    const sites = {
        'www.youtube.com': {
            signedIn: () => window.ytcfg?.get?.('LOGGED_IN'),
            items: () => location.pathname !== '/results' || !window.ytInitialData ? undefined
                : named(window.ytInitialData.contents, 'videoRenderer').map((v) => ({
                    title: words(v.title),
                    about: [words(v.ownerText ?? v.longBylineText), words(v.lengthText)].filter(Boolean).join(' · '),
                    url: 'https://www.youtube.com/watch?v=' + v.videoId,
                    // The pictures of the page itself are AVIF, which we cannot read.
                    image: `https://i.ytimg.com/vi/${v.videoId}/mqdefault.jpg`,
                })),
        },
        'www.netflix.com': {
            signedIn: () => {
                const member = window.netflix?.reactContext?.models?.userInfo?.data?.membershipStatus;
                return member ? member === 'CURRENT_MEMBER' : undefined;
            },
            // The page about the title, instead of playing it at once.
            items: () => !location.pathname.startsWith('/search') ? undefined
                : cards('a[href*="/watch/"]').map((c) => {
                    const id = c.url.match(/\/watch\/(\d+)/)?.[1];
                    return { ...c, url: id && 'https://www.netflix.com/title/' + id };
                }),
        },
        'www.disneyplus.com': {
            signedIn: () => {
                if (/\/(identity|login)\b/.test(location.pathname) || /^\/[a-z]{2}-[a-z]{2}\/?$/.test(location.pathname)) return false;
                return location.pathname.includes('/browse/') && document.querySelector('a[href*="/search"]') ? true : undefined;
            },
            // The page suggests other things until the words have been typed; see SEARCH_DISNEY.
            items: () => !asked || !location.pathname.includes('/search') ? undefined
                : document.querySelector('input')?.value === asked ? cards('a[href*="/browse/entity"]') : undefined,
            suggests: true,
        },
        'www.primevideo.com': {
            signedIn: () => document.querySelector('a[href*="/auth-redirect?signin"]') ? false : undefined,
            items: () => !location.pathname.includes('/search') ? undefined
                : all('article[data-card-title]').map((card) => {
                    const link = card.querySelector('a[href*="/detail/"]');
                    return {
                        title: card.dataset.cardTitle,
                        url: link && link.origin + link.pathname,
                        // What the page itself shows may be AVIF; this one is always JPEG.
                        image: card.querySelector('picture img')?.src,
                    };
                }),
        },
        'www.ertflix.gr': {
            // It shows what it finds to everyone.
            signedIn: () => undefined,
            items: () => {
                const term = new URLSearchParams(location.hash.split('?')[1]).get('kplayer');
                if (!term || document.querySelector('#searchInput')?.value !== term) return undefined;
                // Cards are not links, but the picture has the name that the page of the title goes by.
                // Programmes of the channels have no page.
                return all('app-asset-card').filter((c) => !c.querySelector('app-epg-info-standard')).map((card) => {
                    const image = [...card.querySelectorAll('img')].map((i) => i.dataset.src || i.src)
                        .find((i) => /\/image\/\w+\/ERT_/.test(i));
                    const id = image?.match(/\/image\/\w+\/(ERT_\w+)\//)?.[1];
                    return {
                        title: card.querySelector('[role=button]')?.getAttribute('aria-label') || card.innerText,
                        url: id && 'https://www.ertflix.gr/#/details/' + id,
                        image: image?.replace(/width=\d+/, 'width=480').replace('imageFormat=webp', 'imageFormat=jpeg'),
                    };
                });
            },
        },
        'web.stremio.com': {
            signedIn: () => {
                try {
                    return !!JSON.parse(localStorage.getItem('profile'))?.auth;
                } catch {
                    return undefined;
                }
            },
            items: () => location.hash.startsWith('#/search?') ? cards('a[href*="#/detail/"]') : undefined,
        },
    };
    const site = sites[host];
    if (!site) return;

    if (find) {
        // Nobody sees this page.
        HTMLMediaElement.prototype.play = () => Promise.reject(new DOMException('', 'NotAllowedError'));
    }
    let said, done = !find, last = '', since = 0, first;
    const look = () => {
        const signedIn = site.signedIn();
        if (signedIn !== undefined && signedIn !== said) {
            said = signedIn;
            say(signedIn ? 'in' : 'out');
        }
        if (done || !said && !anyone) return;
        const read = site.items();
        if (!read) return;
        const seen = new Set();
        const items = read.filter((i) => i.title && i.url && !seen.has(i.url) && seen.add(i.url)).slice(0, 30);
        const now = items.map((i) => i.url).join(' ');
        if (now !== last || !since) {
            last = now;
            since = Date.now();
        }
        first ??= now;
        // Results come little by little. Suggestions of the page itself have to give way first, and
        // finding nothing looks the same as not being ready.
        const settled = !now || (site.suggests && now === first) ? 6000 : 1200;
        if (host === 'www.youtube.com' || Date.now() - since >= settled) {
            done = true;
            say(JSON.stringify({ items }));
        }
    };
    if (find) setInterval(look, 300);
    else {
        addEventListener('load', look);
        setInterval(look, 3000);
    }
}
