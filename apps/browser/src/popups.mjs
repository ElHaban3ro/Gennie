// Observación de vistas secundarias. Sin pulsaciones, teclas ni etiquetas arbitrarias del modelo.
export async function inspectPopup(page, target, origin, showCompleted) {
  const reject = code => { throw Object.assign(new Error(code), {code}); };
  const handle = await target.elementHandle({timeout:1500});
  const frame = await handle.ownerFrame();
  const panelSelector = '[role=dialog]:visible,[aria-modal]:has(:visible),dialog[open]:visible';
  const menuSelector = '[role=menu]:visible';
  try {
    const kind = await handle.evaluate((node, origin) => {
      if (location.origin !== origin || !node.matches('button,[role=button]') ||
          node.closest('form,a,input,summary,[disabled],[aria-disabled=true],[inert],[role=menuitem]')) return null;
      const type = node.getAttribute('aria-haspopup');
      const name = (node.getAttribute('aria-label') || node.innerText || '').trim();
      if (!['menu','dialog'].includes(type) || /delete|remove|save|submit|send|borrar|eliminar|guardar|enviar|confirmar/i.test(name)) return null;
      if (type === 'dialog' && !/^(info(rmaci[oó]n|rmation)?|ver|view|details?|detalles?|editar|edit|abrir|open)\b/i.test(name)) return null;
      return type;
    },origin);
    if (!kind || !frame || (showCompleted !== undefined && kind !== 'menu')) reject('popup_unavailable');
    const popup = frame.locator(kind === 'menu' ? menuSelector : panelSelector);
    if (await frame.locator(menuSelector+','+panelSelector).count()) reject('popup_unavailable');
    const open = async () => {
      if (new URL(frame.url()).origin !== origin) reject('routine_origin');
      // Algunos botones informativos solo aparecen al pasar por la fila.
      const row = await handle.evaluateHandle(node => node.closest('[role=row]'));
      try { if (row.asElement()) await row.asElement().hover({timeout:1200}); }
      finally { await row.dispose(); }
      await handle.click({timeout:1500});
      await popup.waitFor({state:'attached',timeout:1500});
      if (new URL(frame.url()).origin !== origin) reject('routine_origin');
    };
    const dismiss = async () => {
      if (await popup.count()) {
        await page.keyboard.press('Escape');
        await popup.waitFor({state:'detached',timeout:1200});
      }
    };
    try {
      await open();
      if (kind === 'dialog') return await popup.evaluate(root => {
        const fields = [...root.querySelectorAll('[role=spinbutton],[role=switch],[role=checkbox],[role=combobox]')]
          .filter(n=>n.getClientRects().length && !n.closest('[aria-hidden=true],[inert]')).slice(0,64)
          .map(n=>({role:n.getAttribute('role'),label:n.getAttribute('aria-label')?.slice(0,120),
            value:n.getAttribute('aria-checked') ?? n.innerText.trim().slice(0,120)}));
        return {kind:'dialog',text:root.innerText.slice(0,6000),fields,truncated:root.innerText.length>6000};
      });
      const entries = popup.locator('[role=menuitem]:visible,[role=menuitemcheckbox]:visible');
      const names = async () => (await entries.allInnerTexts()).slice(0,60).map(s=>s.trim().slice(0,160));
      const options = await names();
      if (showCompleted === undefined) return {kind,options};
      const filter = entries.filter({hasText:/^(?:(?:Mostrar|Ocultar) (?:terminados|completados|finalizados)|(?:Show|Hide) Completed)$/i});
      const showing = async () => {
        if (await filter.count()!==1) reject('popup_filter');
        return /^(Ocultar|Hide) /i.test((await filter.innerText()).trim());
      };
      const changed = await showing() !== showCompleted;
      if (changed) {
        const applyFilter = async () => {
          const allowed = await filter.evaluate((node,origin)=>{
            if (location.origin!==origin || node.closest('a,form,[disabled],[aria-disabled=true],.destructive') ||
              !/^(?:(?:Mostrar|Ocultar) (?:terminados|completados|finalizados)|(?:Show|Hide) Completed)$/i.test(node.innerText.trim())) return false;
            return true;
          },origin);
          if (!allowed) reject('popup_filter');
          await filter.click({timeout:1400});
        };
        await applyFilter();
        await dismiss();
        // El menú puede reflejar el filtro antes de que se actualicen las filas.
        const settled = await frame.evaluate(async () => {
          const start=performance.now();
          let last=start, previous=null;
          while (performance.now()-start<3600) {
            const grids=[...document.querySelectorAll('[role=grid],[role=treegrid],[role=list]')].filter(n=>n.getClientRects().length);
            const signature=grids.map(n=>[n.getAttribute('aria-rowcount'),n.childElementCount,n.innerText.slice(0,16000)]).join('|');
            const now=performance.now();
            if (previous!==signature || grids.some(n=>n.closest('[aria-busy=true]'))) last=now;
            else if (now-start>=1300 && now-last>=400) return true;
            previous=signature;
            await new Promise(resolve=>setTimeout(resolve,100));
          }
          return false;
        });
        await open();
        if (await showing()!==showCompleted) reject('popup_filter');
        if (!settled) {
          // Si no se estabiliza al ampliar la vista, deshacer el filtro ya confirmado.
          if (showCompleted) await applyFilter();
          reject('popup_loading');
        }
      }
      return {kind,options:await names(),changed,show_completed:showCompleted};
    } finally { await dismiss(); }
  } finally { await handle.dispose(); }
}
