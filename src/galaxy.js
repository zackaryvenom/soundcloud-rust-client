(() => {
    if (window.top !== window || window.__zcloudGalaxyMounted) return;
    window.__zcloudGalaxyMounted = true;
    let enabled = window.__RUSTCLOUD_SETTINGS__?.galaxy_motion_enabled !== false;
    let intensity = window.__RUSTCLOUD_SETTINGS__?.galaxy_intensity ?? 100;
    let sky;

    const sync = () => {
        if (!sky) return;
        const now = Date.now();
        for (const [name, period] of [['drift', 24000], ['stars', 32000], ['shoot', 8000], ['twinkle', 5600]]) {
            sky.style.setProperty(`--galaxy-${name}-phase`, `${-(now % period)}ms`);
        }
        sky.dataset.motion = enabled ? 'on' : 'off';
        if (sky.isConnected) {
            void sky.offsetWidth;
            for (const animation of sky.getAnimations({ subtree:true })) {
                animation.cancel();
                animation.play();
            }
        }
    };
    window.__zcloudGalaxySetMotion = value => {
        const next = value === true;
        if (enabled !== next) {
            enabled = next;
            sync();
        }
    };
    window.__zcloudGalaxySetIntensity = value => {
        if (!Number.isInteger(value) || value < 0 || value > 100) {
            console.warn('[zodiac] Ignored invalid galaxy intensity.');
            return;
        }
        intensity = value;
        if (sky) sky.style.setProperty('--galaxy-intensity', String(intensity / 100));
    };
    window.__zcloudGalaxySync = sync;

    const mount = () => {
        if (!document.body || document.getElementById('zcloud-galaxy')) return;
        const style = document.createElement('style');
        const nonce = document.querySelector('script[nonce]')?.nonce;
        if (nonce) style.nonce = nonce;
        style.textContent = `
            #zcloud-galaxy { position:fixed; inset:0; z-index:-1; overflow:hidden;
                pointer-events:none; background:radial-gradient(ellipse at 68% 28%,#282044 0,transparent 55%),linear-gradient(140deg,#080b17,#111129 50%,#080b17); }
            body[data-local-player="false"] #zcloud-galaxy { height:calc(100vh + 79px); }
            body[data-compact="true"] #zcloud-galaxy { top:calc(0px - var(--galaxy-view-top, 0px));
                bottom:auto; height:var(--galaxy-window-height, 100vh); }
            #zcloud-galaxy .galaxy-atmosphere { position:absolute; inset:0; opacity:var(--galaxy-intensity,1); }
            #zcloud-galaxy .galaxy-nebula { position:absolute; inset:-22%;
                background:radial-gradient(ellipse 29% 21% at 67% 35%,#8874ca68,transparent 75%),radial-gradient(ellipse 34% 19% at 53% 59%,#a461bd58,transparent 74%),radial-gradient(ellipse 28% 22% at 85% 70%,#3f8dc65c,transparent 72%),radial-gradient(ellipse 32% 32% at 19% 46%,#a56dc666,transparent 72%);
                animation:galaxy-drift 12s ease-in-out infinite alternate; animation-delay:var(--galaxy-drift-phase); }
            #zcloud-galaxy .galaxy-dust { position:absolute; inset:0; background:linear-gradient(140deg,transparent 24%,#d1aee10c 45%,#91adf211 52%,transparent 73%); }
            #zcloud-galaxy .galaxy-stars { position:absolute; inset:-3%; }
            #zcloud-galaxy .galaxy-stars.moving { animation:galaxy-stars 16s linear infinite alternate; animation-delay:var(--galaxy-stars-phase); }
            #zcloud-galaxy .galaxy-star { position:absolute; left:var(--x); top:var(--y); width:var(--size); height:var(--size); border-radius:50%; background:#faf4ff; opacity:var(--opacity); }
            #zcloud-galaxy .galaxy-star.bright { box-shadow:0 0 7px 1px #e6d9ff99; animation:galaxy-twinkle 2.8s ease-in-out infinite alternate; animation-delay:calc(var(--galaxy-twinkle-phase) + var(--delay)); }
            #zcloud-galaxy .galaxy-comet { position:absolute; left:var(--x); top:var(--y); width:100px; height:2px; opacity:0;
                animation:galaxy-shoot 8s ease-in-out infinite; animation-delay:calc(var(--galaxy-shoot-phase) + var(--delay)); }
            #zcloud-galaxy .galaxy-comet::before { content:""; position:absolute; inset:0; background:linear-gradient(90deg,transparent,#d8c8ff99 75%,#fff); border-radius:50%; box-shadow:0 0 7px #c7b0ff80; }
            #zcloud-galaxy .galaxy-comet::after { content:""; position:absolute; right:0; top:-2px; width:5px; height:5px; border-radius:50%; background:white; box-shadow:0 0 9px 2px #e3d4ff; }
            @keyframes galaxy-drift { from { transform:rotate(-11deg) translate3d(-4%,2%,0) scale(1); } to { transform:rotate(-4deg) translate3d(5%,-4%,0) scale(1.08); } }
            @keyframes galaxy-stars { from { transform:translate3d(-1.5%,1%,0); } to { transform:translate3d(2%,-1.5%,0); } }
            @keyframes galaxy-twinkle { from { opacity:.16; } to { opacity:1; } }
            @keyframes galaxy-shoot { 0%,8% { opacity:0; transform:translate3d(0,0,0) rotate(-25deg); } 12% { opacity:.9; } 23%,100% { opacity:0; transform:translate3d(170px,-80px,0) rotate(-25deg); } }
            #zcloud-galaxy[data-motion="off"] * { animation:none!important; }
            @media (prefers-reduced-motion:reduce) { #zcloud-galaxy * { animation:none!important; } }
        `;
        (document.head || document.documentElement).appendChild(style);
        sky = document.createElement('div');
        sky.id = 'zcloud-galaxy';
        sky.setAttribute('aria-hidden', 'true');
        sky.innerHTML = '<div class="galaxy-atmosphere"><div class="galaxy-nebula"></div><div class="galaxy-dust"></div><div class="galaxy-stars"></div><div class="galaxy-stars moving"></div><div class="galaxy-comet" style="--x:30%;--y:42%;--delay:0s"></div><div class="galaxy-comet" style="--x:65%;--y:70%;--delay:-4s"></div></div>';
        sky.style.setProperty('--galaxy-intensity', String(intensity / 100));
        const fields = sky.querySelectorAll('.galaxy-stars');
        let seed = 9428;
        const random = () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 4294967296; };
        for (let i = 0; i < 120; i++) {
            const star = document.createElement('span');
            star.className = `galaxy-star${i % 13 === 0 ? ' bright' : ''}`;
            star.style.setProperty('--x', `${(random() * 100).toFixed(2)}%`);
            star.style.setProperty('--y', `${(random() * 100).toFixed(2)}%`);
            star.style.setProperty('--size', `${i % 13 === 0 ? 2.5 : (.7 + random() * 1.1).toFixed(1)}px`);
            star.style.setProperty('--opacity', String((.24 + random() * .55).toFixed(2)));
            star.style.setProperty('--delay', `${-(random() * 2.8).toFixed(1)}s`);
            fields[i % 3 === 0 ? 1 : 0].appendChild(star);
        }
        sync();
        document.body.prepend(sky);
    };
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount, { once:true });
    else mount();
})();
