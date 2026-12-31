const host = document.querySelector('.terminal-screen');
if (!host?.isConnected) return;
const theme = getComputedStyle(host);
const term = new Terminal({
    fontSize: 13, fontFamily: 'ui-monospace, monospace', scrollback: 3000,
    theme: {background: theme.backgroundColor, foreground: theme.color, cursor: theme.color},
    linkHandler: {activate() {}}
});
const fit = new FitAddon.FitAddon();
term.loadAddon(fit);
term.open(host);
const send = data => dioxus.send({data});
term.onData(send);
term.onResize(({cols, rows}) => dioxus.send({cols, rows}));
const resize = new ResizeObserver(() => {
    if (!host.clientWidth || !host.clientHeight) return;
    fit.fit();
});
resize.observe(host);
fit.fit();
term.focus();
dioxus.send({cols:term.cols, rows:term.rows});
try {
    while (host.isConnected) {
        const bytes = await dioxus.recv();
        if (!bytes) break;
        await new Promise(resolve => term.write(Uint8Array.from(bytes), resolve));
        dioxus.send('ack');
    }
} finally {
    resize.disconnect();
    term.dispose();
}
