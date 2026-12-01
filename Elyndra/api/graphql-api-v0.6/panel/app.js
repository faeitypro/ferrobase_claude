'use strict';
(() => {
  const root = document.getElementById('app');
  let S = null, tab = 'overview', view = null, timer = null, busy = false;
  const CAP = 90, STEP = 2; // 90 points, un toutes les 2 s = 3 minutes d'historique
  const H = { procRam: [], sysRam: [], procCpu: [], sysCpu: [] }; // historiques en pourcentage
  const pushHist = (a, v) => { a.push(v); if (a.length > CAP) a.shift(); };

  // ---------- utilitaires DOM (aucun innerHTML : les données sont toujours insérées comme texte) ----------
  function el(tag, props, ...kids) {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(props || {})) {
      if (v == null || v === false) continue;
      if (k === 'class') e.className = v;
      else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
      else e.setAttribute(k, v === true ? '' : v);
    }
    for (const c of kids.flat(Infinity)) {
      if (c == null || c === false) continue;
      e.append(c instanceof Node ? c : document.createTextNode(String(c)));
    }
    return e;
  }
  const fmtBytes = b => b >= 1073741824 ? (b / 1073741824).toFixed(2) + ' Go' : (b / 1048576).toFixed(1) + ' Mo';
  const fmtDate = t => t ? new Date(t * 1000).toLocaleString() : '—';
  const fmtAgo = t => {
    if (!t) return '—';
    const d = Math.max(0, Math.floor(Date.now() / 1000) - t);
    if (d < 60) return 'il y a ' + d + ' s';
    if (d < 3600) return 'il y a ' + Math.floor(d / 60) + ' min';
    if (d < 86400) return 'il y a ' + Math.floor(d / 3600) + ' h';
    return 'il y a ' + Math.floor(d / 86400) + ' j';
  };
  const fmtDur = s => {
    const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60);
    return (d ? d + ' j ' : '') + (d || h ? h + ' h ' : '') + m + ' min ' + (s % 60) + ' s';
  };
  const pct = v => (Math.round(v * 10) / 10).toLocaleString('fr-FR') + ' %';

  function toast(msg, bad) {
    const t = el('div', { class: 'toast' + (bad ? ' bad' : '') }, msg);
    document.body.append(t);
    setTimeout(() => t.remove(), 4000);
  }

  async function api(path, body) {
    const opt = body === undefined ? {} : {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Panel-Request': '1' },
      body: JSON.stringify(body),
    };
    const r = await fetch(path, opt);
    let j = {};
    try { j = await r.json(); } catch (_) { /* corps vide */ }
    if (r.status === 401 && path !== '/api/login') { stop(); showLogin(); throw new Error('Session expirée'); }
    if (!r.ok) throw new Error(j.error || ('Erreur ' + r.status));
    return j;
  }

  async function act(path, body, msg) {
    try {
      const j = await api(path, body);
      if (msg) toast(msg);
      await refresh();
      return j;
    } catch (e) {
      toast(e.message, true);
      return null;
    }
  }

  function memo(box, key, build) {
    const k = JSON.stringify(key);
    if (box._k === k) return;
    box._k = k;
    box.replaceChildren(build());
  }

  function table(head, rows, empty) {
    if (!rows.length) return el('p', { class: 'muted' }, empty || 'Aucune donnée');
    return el('div', { class: 'tablewrap' }, el('table', {},
      el('thead', {}, el('tr', {}, head.map(h => el('th', {}, h)))),
      el('tbody', {}, rows.map(r => el('tr', {}, r.map(c => el('td', {}, c)))))));
  }

  function stat(label) {
    const v = el('div', { class: 'val' }, '—');
    const n = el('div', { class: 'card' }, el('div', { class: 'lbl' }, label), v);
    n.set = t => { v.textContent = t; };
    return n;
  }

  // ---------- graphiques : axe vertical en %, grille, axe du temps, légende avec valeurs, survol ----------
  const COLORS = { blue: '#6ea8fe', green: '#4cc38a', amber: '#e5b64a' };
  const fmtAxis = v => v.toLocaleString('fr-FR', { maximumFractionDigits: 2 }) + ' %';
  const niceMax = v => [1, 2, 5, 10, 20, 25, 50, 100].find(m => v <= m) || 100;

  function chartGeometry(canvas) {
    const rect = canvas.getBoundingClientRect();
    return { W: Math.max(240, Math.floor(rect.width)), H: Math.max(120, Math.floor(rect.height)), padL: 56, padR: 12, padT: 10, padB: 26 };
  }

  // Les points s'alignent à droite : le graphique défile vers la gauche au fil du temps.
  function pointX(g, i, n) {
    return g.padL + (g.W - g.padL - g.padR) * (1 - (n - 1 - i) / (CAP - 1));
  }

  function drawChart(canvas, series, opts, hover) {
    const g = chartGeometry(canvas), dpr = window.devicePixelRatio || 1;
    canvas.width = g.W * dpr; canvas.height = g.H * dpr;
    const c = canvas.getContext('2d');
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    const css = getComputedStyle(document.documentElement);
    const lineCol = css.getPropertyValue('--line').trim() || '#252e3a';
    const muted = css.getPropertyValue('--muted').trim() || '#8b97a7';
    const text = css.getPropertyValue('--text').trim() || '#e6e9ee';
    const panel = css.getPropertyValue('--panel').trim() || '#171d25';
    const pw = g.W - g.padL - g.padR, ph = g.H - g.padT - g.padB;
    const n = Math.max(0, ...series.map(x => x.data.length));
    const peak = Math.max(0, ...series.flatMap(x => x.data));
    const max = opts.max || niceMax(peak * 1.15);
    const yOf = v => g.padT + ph - Math.min(Math.max(v, 0), max) / max * ph;

    c.font = '11px system-ui, -apple-system, "Segoe UI", sans-serif';
    c.lineWidth = 1;
    for (let i = 0; i <= 4; i++) { // grille horizontale et axe vertical en %
      const v = max * i / 4, y = yOf(v);
      c.strokeStyle = lineCol; c.beginPath(); c.moveTo(g.padL, y); c.lineTo(g.W - g.padR, y); c.stroke();
      c.fillStyle = muted; c.textAlign = 'right'; c.textBaseline = 'middle'; c.fillText(fmtAxis(v), g.padL - 8, y);
    }
    c.textBaseline = 'top'; c.fillStyle = muted; // axe du temps
    c.textAlign = 'left'; c.fillText('-' + Math.round((CAP - 1) * STEP / 60) + ' min', g.padL, g.H - g.padB + 8);
    c.textAlign = 'right'; c.fillText('maintenant', g.W - g.padR, g.H - g.padB + 8);
    if (n < 2) {
      c.textAlign = 'center'; c.textBaseline = 'middle';
      c.fillText('Collecte des données…', g.padL + pw / 2, g.padT + ph / 2);
      return;
    }

    for (const x of series) {
      const d = x.data;
      c.beginPath();
      d.forEach((v, i) => { const px = pointX(g, i, d.length), py = yOf(v); if (i) c.lineTo(px, py); else c.moveTo(px, py); });
      c.strokeStyle = x.color; c.lineWidth = 2; c.stroke();
      c.lineTo(pointX(g, d.length - 1, d.length), g.padT + ph); c.lineTo(pointX(g, 0, d.length), g.padT + ph); c.closePath();
      c.globalAlpha = 0.12; c.fillStyle = x.color; c.fill(); c.globalAlpha = 1;
    }

    if (hover != null && hover >= 0 && hover < n) { // survol : repère vertical et valeurs exactes
      const hx = pointX(g, hover, n), age = (n - 1 - hover) * STEP;
      c.strokeStyle = muted; c.lineWidth = 1; c.beginPath(); c.moveTo(hx, g.padT); c.lineTo(hx, g.padT + ph); c.stroke();
      const lines = [age === 0 ? 'maintenant' : 'il y a ' + age + ' s',
        ...series.filter(x => x.data[hover] != null).map(x => x.label + ' : ' + pct(x.data[hover]))];
      const bw = Math.max(...lines.map(t => c.measureText(t).width)) + 16, bh = lines.length * 16 + 8;
      const bx = hx + 10 + bw > g.W - g.padR ? hx - 10 - bw : hx + 10, by = g.padT + 4;
      c.fillStyle = panel; c.strokeStyle = lineCol; c.fillRect(bx, by, bw, bh); c.strokeRect(bx, by, bw, bh);
      c.fillStyle = text; c.textAlign = 'left'; c.textBaseline = 'middle';
      lines.forEach((t, i) => c.fillText(t, bx + 8, by + 12 + i * 16));
    }
  }

  function hoverIndex(canvas, series, clientX) {
    const g = chartGeometry(canvas), n = Math.max(0, ...series.map(x => x.data.length));
    if (n < 2) return null;
    const x = clientX - canvas.getBoundingClientRect().left;
    const i = Math.round((n - 1) - (1 - (x - g.padL) / (g.W - g.padL - g.padR)) * (CAP - 1));
    return i >= 0 && i < n ? i : null;
  }

  function chartCard(title, series, opts) {
    const cv = el('canvas', { class: 'chart' }), legend = el('div', { class: 'legend' });
    let hover = null;
    const redraw = () => drawChart(cv, series, opts || {}, hover);
    cv.addEventListener('mousemove', ev => { hover = hoverIndex(cv, series, ev.clientX); redraw(); });
    cv.addEventListener('mouseleave', () => { hover = null; redraw(); });
    const node = el('div', { class: 'card' }, el('div', { class: 'lbl' }, title), legend, cv);
    node.update = values => {
      legend.replaceChildren(...series.map((x, i) => el('span', { class: 'lg' },
        el('i', { class: 'sw sw-' + x.cls }), x.label + ' : ', el('b', {}, values[i]))));
      redraw();
    };
    return node;
  }

  // ---------- vues ----------
  const VIEWS = {};

  VIEWS.overview = () => {
    const c = {
      ram: stat('RAM du processus'), cpu: stat('CPU du processus'),
      sysram: stat('RAM de la machine'), syscpu: stat('CPU de la machine'),
      up: stat('En fonctionnement depuis'), req: stat('Requêtes (total)'),
      err: stat('Erreurs'), sess: stat('Sessions ouvertes'),
      keys: stat('Clés serveur'), db: stat('Connexions base (auth)'),
    };
    const ramChart = chartCard('RAM du programme (en % de la RAM de la machine)',
      [{ label: 'Programme', cls: 'blue', color: COLORS.blue, data: H.procRam }]);
    const sysRamChart = chartCard('RAM utilisée sur la machine (en %)',
      [{ label: 'Utilisée', cls: 'amber', color: COLORS.amber, data: H.sysRam }], { max: 100 });
    const cpuChart = chartCard('CPU (en %)', [
      { label: 'Programme', cls: 'green', color: COLORS.green, data: H.procCpu },
      { label: 'Machine', cls: 'blue', color: COLORS.blue, data: H.sysCpu }]);
    const node = el('div', {},
      el('div', { class: 'grid' }, Object.values(c)),
      el('div', { class: 'charts' }, ramChart, sysRamChart, cpuChart));
    return {
      node,
      update: s => {
        const p = s.process, tot = p.sys_total_bytes || 1;
        const ramPct = p.ram_bytes / tot * 100, sysRamPct = p.sys_used_bytes / tot * 100;
        c.ram.set(fmtBytes(p.ram_bytes) + ' (' + pct(ramPct) + ')');
        c.cpu.set(pct(p.cpu_percent));
        c.sysram.set(pct(sysRamPct) + ' (' + fmtBytes(p.sys_used_bytes) + ' / ' + fmtBytes(p.sys_total_bytes) + ')');
        c.syscpu.set(pct(p.sys_cpu_percent) + ' (' + p.cpu_count + ' cœurs)');
        c.up.set(fmtDur(p.uptime_seconds));
        c.req.set(s.totals.requests);
        c.err.set(s.totals.errors);
        c.sess.set(s.sessions.length);
        c.keys.set(s.keys.length);
        c.db.set(p.db_auth_connections + ' (' + p.db_auth_idle + ' libres)');
        ramChart.update([pct(ramPct) + ' (' + fmtBytes(p.ram_bytes) + ')']);
        sysRamChart.update([pct(sysRamPct) + ' (' + fmtBytes(p.sys_used_bytes) + ' sur ' + fmtBytes(p.sys_total_bytes) + ')']);
        cpuChart.update([pct(p.cpu_percent), pct(p.sys_cpu_percent)]);
      },
    };
  };

  VIEWS.sessions = () => {
    const box = el('div');
    return {
      node: el('div', {}, el('h2', {}, 'Sessions ouvertes'),
        el('p', { class: 'muted' }, 'Tokens de connexion valides. L\'IP et l\'activité sont suivies depuis le démarrage de l\'API.'), box),
      update: s => memo(box, s.sessions, () => table(
        ['Utilisateur', 'Rôle', 'IP', 'Dernière activité', 'Requêtes', 'Créée', 'Expire', ''],
        s.sessions.map(x => [
          x.username, el('span', { class: 'tag' }, x.role), x.ip || '—', x.last_seen ? fmtAgo(x.last_seen) : '—',
          x.requests, fmtDate(x.created_at), x.expires_at ? fmtDate(x.expires_at) : 'Jamais',
          el('button', { class: 'small danger', onclick: () => act('/api/sessions/revoke', { id: x.id }, 'Session révoquée') }, 'Révoquer'),
        ]), 'Aucune session ouverte')),
    };
  };

  VIEWS.users = () => {
    const f = {
      username: el('input', { placeholder: 'Identifiant', autocomplete: 'off' }),
      password: el('input', { type: 'password', placeholder: 'Mot de passe', autocomplete: 'new-password' }),
      name: el('input', { placeholder: 'Nom' }),
      email: el('input', { placeholder: 'Email' }),
      role: el('select'),
    };
    const box = el('div');
    const form = el('form', {
      class: 'row',
      onsubmit: async ev => {
        ev.preventDefault();
        const r = await act('/api/users/create', {
          username: f.username.value, password: f.password.value, name: f.name.value, email: f.email.value, role: f.role.value,
        }, 'Compte créé');
        if (r) { f.username.value = ''; f.password.value = ''; f.name.value = ''; f.email.value = ''; }
      },
    }, Object.values(f), el('button', { type: 'submit' }, 'Créer le compte'));
    return {
      node: el('div', {}, el('h2', {}, 'Créer un compte'), form, el('h2', {}, 'Utilisateurs'), box),
      update: s => {
        if (!f.role.options.length) {
          for (const r of s.roles) f.role.append(el('option', { value: r.name }, r.label + ' (' + r.name + ')'));
          f.role.value = 'user';
        }
        memo(box, [s.users, s.roles], () => table(
          ['Identifiant', 'Nom', 'Email', 'Rôle', 'Sessions', 'Clés', 'Créé', ''],
          s.users.map(u => {
            const sel = el('select', { onchange: () => act('/api/users/role', { user_id: u.id, role: sel.value }, 'Rôle modifié') },
              s.roles.map(r => el('option', { value: r.name }, r.label)));
            sel.value = u.role;
            return [
              u.username, u.name, u.email, sel, u.sessions, u.keys, fmtDate(u.created_at),
              el('span', { class: 'row tight' },
                el('button', { class: 'small ghost', onclick: () => act('/api/users/logout', { user_id: u.id }, 'Sessions révoquées') }, 'Déconnecter'),
                el('button', {
                  class: 'small danger',
                  onclick: () => { if (confirm('Supprimer le compte ' + u.username + ' et ses posts ?')) act('/api/users/delete', { user_id: u.id }, 'Compte supprimé'); },
                }, 'Supprimer')),
            ];
          })));
      },
    };
  };

  VIEWS.keys = () => {
    const account = el('select'), name = el('input', { placeholder: 'Nom de la clé (ex. serveur de jeu)' });
    const result = el('div'), box = el('div');
    let accKey = '';
    const form = el('form', {
      class: 'row',
      onsubmit: async ev => {
        ev.preventDefault();
        const r = await act('/api/keys/create', { user_id: account.value, name: name.value });
        if (!r) return;
        name.value = '';
        result.replaceChildren(el('div', { class: 'keybox' },
          el('strong', {}, 'Clé créée pour ' + r.username + ' : copie-la maintenant, elle ne sera plus jamais affichée.'),
          el('code', {}, r.key),
          el('button', { type: 'button', class: 'small', onclick: () => navigator.clipboard.writeText(r.key).then(() => toast('Copiée')) }, 'Copier'),
          ' ', el('button', { type: 'button', class: 'small ghost', onclick: () => result.replaceChildren() }, 'Fermer')));
      },
    }, account, name, el('button', { type: 'submit' }, 'Créer la clé'));
    return {
      node: el('div', {},
        el('h2', {}, 'Clés serveur'),
        el('p', { class: 'muted' }, 'Une clé identifie un compte (en général de rôle serveur) sans mot de passe et sans expiration. Utilisation : en-tête Authorization: Bearer sk_...'),
        form, result, box),
      update: s => {
        const k = JSON.stringify(s.users.map(u => u.id + u.username + u.role));
        if (k !== accKey) {
          accKey = k;
          const cur = account.value;
          account.replaceChildren(...s.users.map(u => el('option', { value: u.id }, u.username + ' (' + u.role + ')')));
          if (cur) account.value = cur;
        }
        memo(box, s.keys, () => table(['Nom', 'Compte', 'Créée', 'Dernière utilisation', ''],
          s.keys.map(x => [
            x.name, x.username, fmtDate(x.created_at), x.last_used_at ? fmtAgo(x.last_used_at) : 'Jamais',
            el('button', {
              class: 'small danger',
              onclick: () => { if (confirm('Révoquer la clé « ' + x.name + ' » ? Les serveurs qui l\'utilisent seront refusés.')) act('/api/keys/revoke', { id: x.id }, 'Clé révoquée'); },
            }, 'Révoquer'),
          ]), 'Aucune clé'));
      },
    };
  };

  VIEWS.requests = () => {
    const filter = el('input', { placeholder: 'Filtrer (IP, utilisateur, opération, erreur)' });
    const pause = el('input', { type: 'checkbox' });
    const box = el('div');
    let last = null;
    const draw = s => {
      const q = filter.value.trim().toLowerCase();
      const rows = s.requests.filter(r => !q || [r.ip, r.user, r.op, r.error].join(' ').toLowerCase().includes(q));
      box.replaceChildren(table(['Heure', 'IP', 'Utilisateur', 'Auth', 'Requête', 'Résultat', 'Durée'],
        rows.map(r => [
          new Date(r.ts * 1000).toLocaleTimeString(), r.ip, r.user ? r.user + ' (' + r.role + ')' : 'anonyme', r.auth,
          r.op, el('span', { class: r.ok ? 'ok' : 'bad' }, r.ok ? 'OK' : (r.error || 'Erreur')), r.ms + ' ms',
        ]), 'Aucune requête pour le moment'));
    };
    filter.addEventListener('input', () => { if (last) draw(last); });
    return {
      node: el('div', {},
        el('h2', {}, 'Requêtes en direct'),
        el('p', { class: 'muted' }, 'Opération et champs demandés uniquement : les arguments (mots de passe, tokens) ne sont jamais enregistrés. Les ' + 300 + ' plus récentes.'),
        el('div', { class: 'row' }, filter, el('label', {}, pause, ' Figer l\'affichage')), box),
      update: s => { last = s; if (!pause.checked) draw(s); },
    };
  };

  VIEWS.ips = () => {
    const ip = el('input', { placeholder: 'Adresse IP à bloquer' });
    const minutes = el('input', { type: 'number', min: '0', placeholder: 'Minutes (vide = définitif)' });
    const reason = el('input', { placeholder: 'Raison (facultatif)' });
    const box = el('div'), bans = el('div');
    const ban = async (addr, mins, why) => {
      const r = await act('/api/ips/ban', { ip: addr, minutes: mins ? Number(mins) : null, reason: why || null }, 'IP bloquée');
      return r;
    };
    const form = el('form', {
      class: 'row',
      onsubmit: async ev => { ev.preventDefault(); const r = await ban(ip.value, minutes.value, reason.value); if (r) { ip.value = ''; minutes.value = ''; reason.value = ''; } },
    }, ip, minutes, reason, el('button', { type: 'submit', class: 'danger' }, 'Bloquer'));
    return {
      node: el('div', {}, el('h2', {}, 'Bloquer une IP'), form,
        el('h2', {}, 'IP bloquées'), bans, el('h2', {}, 'IP actives'), box),
      update: s => {
        memo(bans, s.bans, () => table(['IP', 'Raison', 'Depuis', 'Expire', ''],
          s.bans.map(b => [b.ip, b.reason, fmtDate(b.created_at), b.expires_at ? fmtDate(b.expires_at) : 'Jamais',
            el('button', { class: 'small', onclick: () => act('/api/ips/unban', { ip: b.ip }, 'IP débloquée') }, 'Débloquer')]),
          'Aucune IP bloquée'));
        memo(box, s.ips, () => table(['IP', 'Dernier utilisateur', 'Requêtes', 'Dernière activité', ''],
          s.ips.map(x => [x.ip, x.user || '—', x.requests, fmtAgo(x.last_seen),
            x.banned ? el('span', { class: 'bad' }, 'Bloquée') : el('button', {
              class: 'small danger',
              onclick: () => {
                const m = prompt('Bloquer ' + x.ip + ' pendant combien de minutes ? (vide = définitif)');
                if (m !== null) ban(x.ip, m.trim(), 'Bloquée depuis la liste des IP actives');
              },
            }, 'Bloquer')]),
          'Aucune activité pour le moment'));
      },
    };
  };

  VIEWS.system = () => {
    const info = el('div'), roles = el('div');
    return {
      node: el('div', {},
        el('h2', {}, 'Serveur'), info,
        el('h2', {}, 'Rôles et permissions'),
        el('p', { class: 'muted' }, 'Les rôles se définissent dans src/roles.rs (fabrique de rôles). Le rôle d\'un compte se change dans l\'onglet Utilisateurs.'),
        roles,
        el('h2', {}, 'Arrêt'),
        el('p', { class: 'muted' }, 'Éteint l\'API et ce panel. Il faudra relancer le programme (ou le service) pour la redémarrer.'),
        el('button', {
          class: 'danger',
          onclick: () => { if (prompt('Pour confirmer l\'arrêt de l\'API, tape ETEINDRE') === 'ETEINDRE') act('/api/shutdown', {}, 'Arrêt en cours...'); },
        }, 'Éteindre l\'API')),
      update: s => {
        memo(info, s.server, () => {
          const v = s.server;
          const rows = [
            ['Version du binaire', v.version], ['Dernière version annoncée', v.latest],
            ['API', (v.tls ? 'https://' : 'http://') + v.api_addr + v.graphql_path],
            ['Base auth', v.db_auth], ['Base data', v.db_data], ['Panel', 'http://' + v.panel_addr],
            ['Démarrée le', fmtDate(v.started_at)],
          ];
          return el('div', { class: 'card' }, el('dl', {}, rows.map(([k, x]) => [el('dt', {}, k), el('dd', {}, x)])));
        });
        memo(roles, s.roles, () => table(['Rôle', 'Libellé', 'Description', 'Permissions'],
          s.roles.map(r => [r.name, r.label, r.description, r.permissions.join(', ')])));
      },
    };
  };

  // ---------- onglet « Routes » : documentation lue dans le schéma réel ----------
  let ROUTES = null; // chargée une seule fois (elle ne change pas tant que l'API tourne)

  function copyBtn(text) {
    return el('button', {
      class: 'small ghost',
      onclick: () => {
        const done = () => toast('Copié');
        if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(done, () => toast('Copie impossible', true));
        else toast('Copie impossible', true);
      },
    }, 'Copier');
  }

  function codeBlock(text, label) {
    return el('div', { class: 'code' },
      el('div', { class: 'codehead' }, el('span', { class: 'muted' }, label || 'Exemple'), copyBtn(text)),
      el('pre', {}, el('code', {}, text)));
  }

  function section(title, count, ...children) {
    return el('section', {}, el('h2', {}, title, count == null ? null : el('span', { class: 'count' }, count)), ...children);
  }

  function opCard(op) {
    const args = (op.args || []);
    return el('details', { class: 'op' },
      el('summary', {},
        el('span', { class: 'tag tag-' + op.kind }, op.kind === 'query' ? 'requête' : 'mutation'),
        el('b', {}, op.name),
        el('span', { class: 'muted' }, ' → '), el('code', {}, op.returns)),
      el('div', { class: 'opbody' },
        op.description ? el('p', {}, op.description) : null,
        el('p', {}, el('span', { class: 'muted' }, 'Accès : '), op.access || '—'),
        el('div', { class: 'lbl' }, 'Options'),
        args.length
          ? table(['Nom', 'Type', 'Obligatoire', 'Défaut'],
            args.map(a => [a.name, el('code', {}, a.type), a.required ? el('span', { class: 'ok' }, 'oui') : 'non', a.default || '—']))
          : el('p', { class: 'muted' }, 'Aucune option'),
        el('p', {}, el('span', { class: 'muted' }, 'Retour : '), el('code', {}, op.returns),
          el('span', { class: 'muted' }, ' (voir la section Types)')),
        (op.errors || []).length
          ? el('p', {}, el('span', { class: 'muted' }, 'Erreurs possibles : '), ...op.errors.map(c => el('span', { class: 'tag' }, c)))
          : null,
        op.example ? codeBlock(op.example) : null));
  }

  function typeCard(t) {
    return el('details', { class: 'op' },
      el('summary', {}, el('span', { class: 'tag' }, t.kind), el('b', {}, t.name),
        el('span', { class: 'muted' }, ' · ' + t.fields.length + ' champs')),
      el('div', { class: 'opbody' },
        t.description ? el('p', {}, t.description) : null,
        table(['Champ', 'Type', 'Options'], t.fields.map(f => [
          f.name, el('code', {}, f.returns),
          (f.args || []).length ? (f.args || []).map(a => a.name + ': ' + a.type).join(', ') : '—',
        ]))));
  }

  function httpCard(r) {
    const headers = r.headers || [];
    return el('details', { class: 'op' },
      el('summary', {}, el('span', { class: 'tag tag-' + (r.method === 'POST' ? 'mutation' : 'query') }, r.method),
        el('b', {}, r.path), el('span', { class: 'muted' }, ' · ' + r.access)),
      el('div', { class: 'opbody' },
        r.notes ? el('p', {}, r.notes) : null,
        headers.length ? el('div', {}, el('div', { class: 'lbl' }, 'En-têtes'),
          el('ul', {}, headers.map(h => el('li', {}, el('code', {}, h))))) : null,
        r.body ? el('div', {}, el('div', { class: 'lbl' }, 'Corps'), el('pre', {}, el('code', {}, r.body))) : null,
        el('p', {}, el('span', { class: 'muted' }, 'Réponse : '), r.returns),
        r.example ? codeBlock(r.example, 'Exemple (terminal)') : null));
  }

  VIEWS.routes = () => {
    const filter = el('input', { placeholder: "Filtrer (route, opération, option, type, code d'erreur)" });
    const box = el('div');
    const node = el('div', {},
      el('h2', {}, 'Routes et opérations'),
      el('p', { class: 'muted' }, "Liste produite à partir du schéma réel de l'API : elle suit automatiquement le code. Clique une ligne pour voir ses options, son retour et un exemple."),
      el('div', { class: 'row' }, filter),
      box);

    const render = () => {
      if (!ROUTES) return;
      const q = filter.value.trim().toLowerCase();
      const keep = (...parts) => !q || JSON.stringify(parts).toLowerCase().includes(q);
      const g = ROUTES.graphql || {};
      const http = (ROUTES.http || []).filter(r => keep(r.method, r.path, r.access, r.notes, r.returns));
      const queries = (g.queries || []).filter(o => keep(o.name, o.returns, o.access, o.args, o.errors, o.description));
      const mutations = (g.mutations || []).filter(o => keep(o.name, o.returns, o.access, o.args, o.errors, o.description));
      const types = (ROUTES.types || []).filter(t => keep(t.name, t.kind, t.fields));
      const errors = (ROUTES.errors || []).filter(e => keep(e.code, e.meaning));
      const panel = (ROUTES.panel || []).filter(r => keep(r.method, r.path, r.body, r.returns));
      const none = el('p', { class: 'muted' }, 'Aucun résultat pour ce filtre');

      box.replaceChildren(
        section('Routes HTTP', http.length, http.length ? el('div', { class: 'ops' }, http.map(httpCard)) : none),
        section('GraphQL — requêtes', queries.length,
          el('p', { class: 'muted' }, 'Point d\'entrée unique : ' + (g.endpoint || '/graphql') + ', méthode POST. Introspection ' + (g.introspection ? 'activée' : 'désactivée') + '.'),
          queries.length ? el('div', { class: 'ops' }, queries.map(opCard)) : none),
        section('GraphQL — mutations', mutations.length, mutations.length ? el('div', { class: 'ops' }, mutations.map(opCard)) : none),
        section('Types (retours et entrées)', types.length, types.length ? el('div', { class: 'ops' }, types.map(typeCard)) : none),
        section("Codes d'erreur", errors.length,
          errors.length ? table(['Code', 'Signification'], errors.map(e => [el('span', { class: 'tag' }, e.code), e.meaning])) : none),
        section('Routes du panel (local uniquement)', panel.length,
          panel.length ? table(['Méthode', 'Chemin', 'Corps', 'Réponse'], panel.map(r => [r.method, el('code', {}, r.path), el('code', {}, r.body), r.returns])) : none),
        el('ul', { class: 'muted' }, (ROUTES.notes || []).map(n => el('li', {}, n))));
    };

    filter.addEventListener('input', render);
    if (ROUTES) {
      render();
    } else {
      box.replaceChildren(el('p', { class: 'muted' }, 'Chargement…'));
      api('/api/routes')
        .then(d => { ROUTES = d; if (tab === 'routes') render(); })
        .catch(e => box.replaceChildren(el('p', { class: 'bad' }, e.message)));
    }
    return { node, update: () => {} };
  };

  // ---------- application ----------
  const TABS = [['overview', 'Vue d\'ensemble'], ['sessions', 'Sessions'], ['users', 'Utilisateurs'], ['keys', 'Clés serveur'],
    ['requests', 'Requêtes'], ['ips', 'IP'], ['routes', 'Routes'], ['system', 'Système']];

  function setStatus(on) {
    const d = document.getElementById('status');
    if (d) d.replaceChildren(el('span', { class: 'dot' + (on ? ' on' : '') }), on ? 'En ligne' : 'Hors ligne');
  }

  function setTab(id) {
    tab = id;
    view = VIEWS[id]();
    document.getElementById('main').replaceChildren(view.node);
    for (const b of document.querySelectorAll('.tab')) b.classList.toggle('active', b.dataset.id === id);
    if (S) view.update(S);
  }

  function showApp() {
    const nav = el('nav', {}, TABS.map(([id, label]) => el('button', { class: 'tab', 'data-id': id, onclick: () => setTab(id) }, label)));
    const head = el('header', {},
      el('div', { class: 'brand' }, 'graphql-api'), el('span', { id: 'status', class: 'muted' }),
      el('div', { class: 'spacer' }),
      el('button', { class: 'ghost', onclick: async () => { try { await api('/api/logout', {}); } catch (_) { /* ignoré */ } stop(); showLogin(); } }, 'Déconnexion'));
    root.replaceChildren(head, nav, el('main', { id: 'main' }));
    setTab(tab);
  }

  function showLogin() {
    const u = el('input', { placeholder: 'Identifiant', autocomplete: 'username' });
    const p = el('input', { type: 'password', placeholder: 'Mot de passe', autocomplete: 'current-password' });
    const form = el('form', {
      onsubmit: async ev => {
        ev.preventDefault();
        try { await api('/api/login', { username: u.value, password: p.value }); start(); } catch (e) { toast(e.message, true); }
      },
    }, u, p, el('button', { type: 'submit' }, 'Connexion'));
    root.replaceChildren(el('div', { class: 'login' }, el('h1', {}, 'Administration'), el('p', { class: 'muted' }, 'Accès local uniquement'), form));
    u.focus();
  }

  async function refresh() {
    if (busy) return;
    busy = true;
    try {
      S = await api('/api/state');
      setStatus(true);
      const p = S.process, tot = p.sys_total_bytes || 1;
      pushHist(H.procRam, p.ram_bytes / tot * 100); pushHist(H.sysRam, p.sys_used_bytes / tot * 100);
      pushHist(H.procCpu, p.cpu_percent); pushHist(H.sysCpu, p.sys_cpu_percent);
      if (view) view.update(S);
    } catch (e) {
      if (e.message !== 'Session expirée') setStatus(false);
    } finally {
      busy = false;
    }
  }

  function start() { showApp(); refresh(); timer = setInterval(refresh, 2000); }
  function stop() { if (timer) clearInterval(timer); timer = null; S = null; ROUTES = null; for (const k in H) H[k].length = 0; }
  window.addEventListener('resize', () => { if (view && S && tab === 'overview') view.update(S); });

  // Démarrage : si une session existe déjà, on entre directement.
  fetch('/api/state').then(r => { if (r.ok) start(); else showLogin(); }).catch(showLogin);
})();
