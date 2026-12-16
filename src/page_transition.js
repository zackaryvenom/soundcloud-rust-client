(() => {
    if (window.top !== window) return;
    const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
    let activeAnimation = null;
    const cancel = () => {
        if (activeAnimation) activeAnimation.cancel();
        activeAnimation = null;
    };
    reducedMotion.addEventListener('change', event => {
        if (event.matches) cancel();
    });
    window.__zcloudAnimatePage = element => {
        cancel();
        if (!element || !element.isConnected || reducedMotion.matches) return;
        const animation = element.animate(
            [{ opacity:0, transform:'translateY(5px)' }, { opacity:1, transform:'translateY(0)' }],
            { duration:200, easing:'ease' }
        );
        activeAnimation = animation;
        animation.onfinish = () => {
            if (activeAnimation === animation) activeAnimation = null;
        };
    };
})();
