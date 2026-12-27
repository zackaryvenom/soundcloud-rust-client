(() => {
    if (window.top !== window || window.__zcloudGalaxyMounted) return;
    window.__zcloudGalaxyMounted = true;
    let enabled = window.__RUSTCLOUD_SETTINGS__?.galaxy_motion_enabled !== false;
    let intensity = window.__RUSTCLOUD_SETTINGS__?.galaxy_intensity ?? 100;
    let sky;

    const sync = () => {
        if (!sky) return;
        const now = Date.now();
        for (const [name, period] of [['drift', 56000]]) {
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

    // The chosen background color. The original one keeps the three-colored look.
    window.__zodiacSetBackground = color => {
        const root = document.documentElement;
        if (!root?.style || !root.dataset) return;
        const custom = /^#[0-9a-f]{6}$/i.test(color || '') && color.toLowerCase() !== '#2a2030';
        if (custom) root.style.setProperty('--zodiac-bg', color);
        else root.style.removeProperty?.('--zodiac-bg');
        root.dataset.zodiacBg = custom ? 'custom' : 'original';
    };

    const mount = () => {
        if (!document.body || document.getElementById('zcloud-galaxy')) return;
        const style = document.createElement('style');
        const nonce = document.querySelector('script[nonce]')?.nonce;
        if (nonce) style.nonce = nonce;
        style.textContent = `
            #zcloud-galaxy { position:fixed; inset:0; z-index:-1; overflow:hidden; pointer-events:none;
                background:linear-gradient(150deg,#1a1726,#2a2030 55%,#1d1723); }
            /* The Library view is a smaller window on top, so it draws the same picture shifted into place. */
            body[data-local-player] #zcloud-galaxy { inset:auto; top:calc(0px - var(--galaxy-view-top, 0px)); left:calc(0px - var(--galaxy-view-left, 0px));
                width:calc(100vw + var(--galaxy-view-left, 0px) + var(--galaxy-view-right, 0px)); height:var(--galaxy-window-height, 100vh); }
            #zcloud-galaxy .galaxy-atmosphere { position:absolute; inset:0; opacity:var(--galaxy-intensity,1); }
            /* Soft-edged gradients, not blur filters: they look the same and cost far less to move. */
            #zcloud-galaxy .galaxy-light { position:absolute; animation:galaxy-wander 28s ease-in-out infinite alternate; animation-delay:var(--galaxy-drift-phase); will-change:transform; }
            #zcloud-galaxy .warm { width:76%; height:104%; right:-18%; top:-31%; background:radial-gradient(closest-side,#c07a48 18%,#c07a4800); opacity:.62; }
            #zcloud-galaxy .cool { width:70%; height:92%; left:18%; bottom:-42%; background:radial-gradient(closest-side,#6f74b8 18%,#6f74b800); opacity:.68; animation-direction:alternate-reverse; }
            #zcloud-galaxy .rose { width:62%; height:85%; left:-25%; top:9%; background:radial-gradient(closest-side,#6e3f66 18%,#6e3f6600); opacity:.6; }
            /* A chosen color tints the whole picture, kept dark enough to read text on. */
            :root[data-zodiac-bg="custom"] #zcloud-galaxy { background:color-mix(in srgb,var(--zodiac-bg) 30%,#100e15); }
            :root[data-zodiac-bg="custom"] #zcloud-galaxy .warm { background:radial-gradient(closest-side,color-mix(in srgb,var(--zodiac-bg) 75%,#fff) 18%,transparent); opacity:.5; }
            :root[data-zodiac-bg="custom"] #zcloud-galaxy .cool { background:radial-gradient(closest-side,var(--zodiac-bg) 18%,transparent); opacity:.75; }
            :root[data-zodiac-bg="custom"] #zcloud-galaxy .rose { background:radial-gradient(closest-side,color-mix(in srgb,var(--zodiac-bg) 70%,#000) 18%,transparent); opacity:.8; }
            @keyframes galaxy-wander { to { transform:translate3d(14%,10%,0) scale(1.15); } }
            #zcloud-galaxy[data-motion="off"] * { animation:none!important; }
            @media (prefers-reduced-motion:reduce) { #zcloud-galaxy * { animation:none!important; } }
        `;
        (document.head || document.documentElement).appendChild(style);
        sky = document.createElement('div');
        sky.id = 'zcloud-galaxy';
        sky.setAttribute('aria-hidden', 'true');
        sky.innerHTML = '<div class="galaxy-atmosphere"><i class="galaxy-light warm"></i><i class="galaxy-light cool"></i><i class="galaxy-light rose"></i></div>';
        sky.style.setProperty('--galaxy-intensity', String(intensity / 100));
        sync();
        document.body.prepend(sky);
    };
    window.__zodiacSetBackground(window.__RUSTCLOUD_SETTINGS__?.background_color);
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount, { once:true });
    else mount();
})();
