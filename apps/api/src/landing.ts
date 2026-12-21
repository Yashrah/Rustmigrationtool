export const landingPage = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="description" content="Connect your coding agent to an MCP server for Python-to-Rust migration planning.">
  <meta name="theme-color" content="#101010">
  <title>Migration Factory — Python to Rust</title>
  <link rel="preconnect" href="https://fonts.googleapis.com">
  <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
  <link href="https://fonts.googleapis.com/css2?family=DM+Sans:wght@400;500;600;700&family=Space+Grotesk:wght@400;500;600;700&display=swap" rel="stylesheet">
  <style>
    :root { color-scheme: dark; --ink: #101010; --paper: #f4f1ea; --copper: #df9a65; --muted: rgb(244 241 234 / .7); --line: rgb(244 241 234 / .18); --subtle: rgb(244 241 234 / .05); }
    * { box-sizing: border-box; }
    html { scroll-behavior: smooth; }
    body { margin: 0; background: var(--ink); color: var(--paper); font-family: 'DM Sans', sans-serif; -webkit-font-smoothing: antialiased; }
    ::selection { background: var(--copper); color: var(--ink); }
    a { color: inherit; text-decoration: none; }
    a:focus-visible { outline: 2px solid var(--copper); outline-offset: 5px; }
    .shell { width: min(100% - 48px, 1360px); margin: auto; }
    .nav { height: 82px; display: flex; align-items: center; justify-content: space-between; border-bottom: 1px solid var(--line); }
    .brand { display: inline-flex; align-items: center; gap: 11px; font-family: 'Space Grotesk', sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -.035em; }
    .brand-mark { width: 30px; height: 30px; display: grid; place-items: center; border: 1px solid var(--copper); color: var(--copper); font-size: 17px; }
    .nav-right { display: flex; align-items: center; gap: 30px; }
    .nav-link { font-size: 13px; color: var(--muted); transition: color .2s; }
    .nav-link:hover { color: var(--paper); }
    .github { display: flex; align-items: center; gap: 9px; color: var(--paper); }
    .github svg { width: 15px; height: 15px; }
    .hero { display: grid; gap: 54px; padding: 90px 0 80px; }
    .tag { display: inline-flex; align-items: center; gap: 9px; margin-bottom: 29px; color: var(--copper); font-size: 12px; font-weight: 700; letter-spacing: .08em; text-transform: uppercase; }
    .tag-dot { width: 7px; height: 7px; background: var(--copper); border-radius: 50%; }
    h1 { margin: 0; max-width: 720px; font-family: 'Space Grotesk', sans-serif; font-size: clamp(48px, 6vw, 84px); font-weight: 500; line-height: 1.04; letter-spacing: -.055em; }
    h1 span { color: var(--copper); }
    .intro { max-width: 515px; margin: 25px 0 0; color: var(--muted); font-size: 16px; line-height: 1.75; }
    .actions { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 34px; }
    .button { display: inline-flex; min-height: 49px; align-items: center; justify-content: center; gap: 11px; padding: 0 19px; font-size: 13px; font-weight: 700; transition: background .2s, color .2s, border-color .2s; }
    .button-primary { color: var(--ink); background: var(--copper); border: 0; cursor: pointer; font-family: inherit; }
    .button-primary:hover { background: var(--paper); }
    .button-secondary { border: 1px solid var(--line); }
    .button-secondary:hover { border-color: var(--paper); }
    .button svg { width: 15px; height: 15px; }
    .micro { margin: 23px 0 0; color: var(--muted); font-size: 12px; }
    .micro code, code { font-family: ui-monospace, SFMono-Regular, Consolas, monospace; }
    .micro code { color: var(--paper); }
    .diagram { position: relative; overflow: hidden; border: 1px solid var(--line); background: var(--subtle); min-height: 390px; display: flex; flex-direction: column; }
    .diagram::before { content: ''; position: absolute; inset: 0; background-image: linear-gradient(var(--line) 1px, transparent 1px), linear-gradient(90deg, var(--line) 1px, transparent 1px); background-size: 42px 42px; opacity: .24; pointer-events: none; }
    .diagram-head, .diagram-foot { position: relative; display: flex; align-items: center; justify-content: space-between; padding: 20px 23px; font-size: 11px; letter-spacing: .07em; text-transform: uppercase; color: var(--muted); }
    .diagram-head { border-bottom: 1px solid var(--line); }
    .diagram-head strong { color: var(--paper); font-weight: 600; letter-spacing: .04em; }
    .diagram-foot { margin-top: auto; border-top: 1px solid var(--line); }
    .diagram-foot span:last-child { color: var(--copper); }
    .flow { position: relative; padding: 38px 22px; display: grid; gap: 17px; align-content: center; flex: 1; }
    .flow-top { display: flex; align-items: center; justify-content: center; gap: 0; }
    .node { border: 1px solid var(--line); background: var(--ink); min-width: 0; text-align: center; padding: 13px 12px; }
    .node small { display: block; color: var(--muted); font-size: 10px; margin-top: 5px; letter-spacing: .02em; }
    .node b { display: block; font-family: 'Space Grotesk', sans-serif; font-size: 13px; font-weight: 600; }
    .client, .server { width: 36%; max-width: 156px; }
    .server { border-color: var(--copper); }
    .connector { width: 19%; max-width: 75px; height: 1px; background: var(--line); position: relative; }
    .connector::after { content: ''; position: absolute; top: -3px; left: 0; width: 7px; height: 7px; border-radius: 50%; background: var(--copper); animation: travel 3s ease-in-out infinite; }
    .pipe { width: 1px; height: 20px; background: var(--line); margin: -17px auto; }
    .factory { width: min(100%, 420px); margin: auto; border: 1px solid var(--line); background: var(--ink); padding: 18px; }
    .factory-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 12px; font-weight: 700; }
    .factory-head span { color: var(--copper); font-family: ui-monospace, monospace; font-size: 10px; font-weight: 400; }
    .stages { display: flex; margin-top: 17px; gap: 5px; }
    .stage { flex: 1; min-width: 0; border-top: 2px solid var(--line); padding-top: 10px; color: var(--muted); font-size: 10px; white-space: nowrap; text-align: center; }
    .stage:nth-child(1) { animation: stage 8s 0s infinite; }
    .stage:nth-child(2) { animation: stage 8s 2s infinite; }
    .stage:nth-child(3) { animation: stage 8s 4s infinite; }
    .stage:nth-child(4) { animation: stage 8s 6s infinite; }
    @keyframes travel { 0% { transform: translateX(0); opacity: 0; } 20% { opacity: 1; } 80% { opacity: 1; } 100% { transform: translateX(60px); opacity: 0; } }
    @keyframes stage { 0%, 24% { border-color: var(--copper); color: var(--paper); } 30%, 100% { border-color: var(--line); color: var(--muted); } }
    .metrics { border-top: 1px solid var(--line); padding: 27px 0 36px; display: grid; gap: 26px; }
    .metrics-label { color: var(--muted); font-size: 11px; line-height: 1.6; letter-spacing: .05em; text-transform: uppercase; }
    .metrics-label strong { display: block; color: var(--paper); font-size: 12px; font-weight: 600; }
    .figures { display: grid; grid-template-columns: repeat(3, 1fr); gap: 16px; }
    .figure { border-left: 1px solid var(--line); padding-left: 16px; }
    .figure strong { display: block; font-family: 'Space Grotesk', sans-serif; font-size: clamp(23px, 3vw, 36px); font-weight: 500; letter-spacing: -.04em; font-variant-numeric: tabular-nums; }
    .figure span { display: block; margin-top: 5px; color: var(--muted); font-size: 11px; line-height: 1.4; }
    .footer { padding: 20px 0 30px; border-top: 1px solid var(--line); color: var(--muted); font-size: 11px; display: flex; justify-content: space-between; gap: 20px; }
    @media (min-width: 850px) { .hero { grid-template-columns: 1.03fr .97fr; align-items: center; gap: 7%; min-height: 630px; padding: 90px 0; } .metrics { grid-template-columns: 1fr 2fr; align-items: center; } .flow { padding: 38px; } }
    @media (max-width: 480px) { .shell { width: min(100% - 32px, 1360px); } .nav { height: 70px; } .nav-right { gap: 16px; } .nav-link:first-child { display: none; } .hero { padding: 66px 0 56px; gap: 42px; } .diagram { min-height: 350px; } .flow { padding: 30px 14px; } .stage { font-size: 9px; } .figures { gap: 8px; } .figure { padding-left: 10px; } .footer { flex-direction: column; } }
    @media (prefers-reduced-motion: reduce) { html { scroll-behavior: auto; } .connector::after, .stage { animation: none !important; } .connector::after { left: 50%; } .stage:last-child { border-color: var(--copper); color: var(--paper); } }

    .connect-panel { max-width: 520px; padding: 20px; margin-top: 18px; border: 1px solid var(--line); background: var(--subtle); }
    .connect-panel[hidden] { display: none; }
    .connect-panel label { display: block; margin-bottom: 9px; font-size: 12px; font-weight: 700; }
    .endpoint-box { display: flex; border: 1px solid var(--line); min-height: 48px; }
    .endpoint-box input { min-width: 0; width: 100%; padding: 12px; border: 0; background: transparent; color: var(--paper); font: 12px ui-monospace, monospace; }
    .copy-button { border: 0; border-left: 1px solid var(--line); padding: 0 16px; color: var(--paper); background: var(--subtle); cursor: pointer; font: 700 12px 'DM Sans', sans-serif; }
    .copy-button:hover { background: var(--line); }
    .connect-hint { color: var(--muted); font-size: 12px; line-height: 1.6; margin: 10px 0 0; }
    .copy-status { color: var(--copper); margin: 5px 0 0; font-size: 12px; }
    .copy-status:empty { display: none; }
    button:focus-visible, input:focus-visible { outline: 2px solid var(--copper); outline-offset: 3px; }
    @media (max-width: 480px) { .endpoint-box { flex-direction: column; } .copy-button { border-left: 0; border-top: 1px solid var(--line); min-height: 44px; } }
  </style>
</head>
<body>
  <div class="shell">
    <header class="nav">
      <a class="brand" href="/" aria-label="Migration Factory home"><span class="brand-mark" aria-hidden="true">M</span><span>migration.factory</span></a>
      <nav class="nav-right" aria-label="Main navigation">
        <a class="nav-link" href="#connect-panel" data-open-mcp>MCP setup</a>
        <a class="nav-link github" href="https://github.com/hariria/rust-migration-tool">GitHub <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M7 17 17 7M8 7h9v9"/></svg></a>
      </nav>
    </header>
    <main>
      <section class="hero" aria-labelledby="hero-title">
        <div>
          <div class="tag"><span class="tag-dot" aria-hidden="true"></span> Built for coding agents</div>
          <h1 id="hero-title">Your agent.<br>Python to Rust.<br><span>One connection.</span></h1>
          <p class="intro">Connect your coding agent through MCP. Give it a repository, create a migration plan, and follow the work on the Board.</p>
          <div class="actions">
            <button type="button" class="button button-primary" id="connect-toggle" aria-expanded="false" aria-controls="connect-panel">Connect with MCP <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M5 12h14m-5-5 5 5-5 5"/></svg></button>
            <a class="button button-secondary" href="https://github.com/hariria/rust-migration-tool">Explore the repository</a>
          </div>
          <div class="connect-panel" id="connect-panel" hidden>
            <label for="mcp-endpoint">MCP server URL</label>
            <div class="endpoint-box"><input id="mcp-endpoint" readonly value="https://rust-migration-tool-api.vercel.app/migrate"><button class="copy-button" id="copy-endpoint" type="button">Copy</button></div>
            <p class="copy-status" id="copy-status" role="status"></p>
            <p class="connect-hint">Paste this URL into a remote Streamable HTTP MCP client.</p>
          </div>
          <noscript><p class="micro"><a href="https://github.com/hariria/rust-migration-tool#connect-an-mcp-client">View MCP setup instructions on GitHub</a></p></noscript>
        </div>
        <div class="diagram" role="img" aria-label="Conceptual workflow: a coding agent connects through MCP to the migration factory, which discovers, plans, migrates, and verifies work.">
          <div class="diagram-head"><strong>The migration loop</strong><span>Conceptual flow</span></div>
          <div class="flow" aria-hidden="true">
            <div class="flow-top"><div class="node client"><b>Your agent</b><small>MCP client</small></div><div class="connector"></div><div class="node server"><b>/migrate</b><small>MCP endpoint</small></div></div>
            <div class="pipe"></div>
            <div class="factory"><div class="factory-head">Migration factory <span>→ BOARD</span></div><div class="stages"><span class="stage">Discover</span><span class="stage">Plan</span><span class="stage">Migrate</span><span class="stage">Verify</span></div></div>
          </div>
          <div class="diagram-foot"><span>From source to evidence</span><span>Python → Rust</span></div>
        </div>
      </section>
      <section class="metrics" aria-label="Illustrative factory metrics">
        <div class="metrics-label"><strong>Imagine the factory at scale</strong>Illustrative figures, not measured results</div>
        <div class="figures"><div class="figure"><strong>200</strong><span>projects</span></div><div class="figure"><strong>18,400</strong><span>cases compared</span></div><div class="figure"><strong>2.9M</strong><span>agent tokens</span></div></div>
      </section>
    </main>
    <footer class="footer"><span>Migration Factory · An open-source experiment</span><span>Python to Rust, with evidence.</span></footer>
  </div>
<script>
    const toggle = document.getElementById('connect-toggle');
    const panel = document.getElementById('connect-panel');
    const endpoint = document.getElementById('mcp-endpoint');
    const status = document.getElementById('copy-status');
    function showConnect(open) {
      panel.hidden = !open;
      toggle.setAttribute('aria-expanded', String(open));
    }
    toggle.addEventListener('click', () => showConnect(panel.hidden));
    document.querySelectorAll('[data-open-mcp]').forEach((link) => link.addEventListener('click', (event) => {
      event.preventDefault();
      showConnect(true);
      toggle.focus();
    }));
    document.getElementById('copy-endpoint').addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(endpoint.value);
        status.textContent = 'Copied.';
      } catch {
        endpoint.focus();
        endpoint.select();
        status.textContent = 'Select and copy the URL.';
      }
    });
  </script>
</body>
</html>`;
