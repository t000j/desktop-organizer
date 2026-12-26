'use strict';
const $ = id => document.getElementById(id);
const all = (selector, root = document) => Array.from(root.querySelectorAll(selector));
const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const post = (cmd, args = {}) => window.chrome.webview.postMessage({cmd, ...args});
const page = (name, id = '', data = null) => post('page', {page:name, id, data});
const hex = color => '#' + ((Number(color) >>> 0) & 0xffffff).toString(16).padStart(6, '0');
const rgb = id => parseInt($(id).value.slice(1), 16);
const val = id => $(id)?.value ?? '';
const on = id => !!$(id)?.checked;
const number = id => val(id) === '' ? null : Number(val(id));
const date = seconds => seconds ? new Date(seconds * 1000).toLocaleString('zh-CN', {hour12:false}) : '早期版本';
const checked = flag => flag ? ' checked' : '';
const disabled = flag => flag ? ' disabled' : '';
const types = {clock:'时钟',weather:'天气',music:'音乐播放器',calendar:'日历',todo:'待办事项',note:'便签',focus:'番茄钟',
  recent:'最近文件',clipboard:'剪贴板',launcher:'快捷启动',photos:'照片墙',countdown:'倒计时',monitor:'系统监控',activity:'工作统计',wallpaper:'壁纸轮换'};
const actions = {reference:'添加引用',move:'移动',copy:'复制',rename:'重命名',delete:'删除到恢复区',tag:'添加标签',review:'待确认',ignore:'忽略',detach:'移除引用'};
const kinds = {'virtual-panel':'放入虚拟面板','real-folder':'移动到真实目录',tag:'添加标签',confirm:'待确认',ignore:'忽略'};
const icons = {
  panels:'M3 4h7v16H3z M14 4h7v6h-7z M14 14h7v6h-7z',
  theme:'M12 3a9 9 0 1 0 0 18h1a2 2 0 0 0 0-4c-2 0-2-4 1-4h4c5 0 3-10-6-10 M7 10h.1 M11 7h.1 M16 8h.1 M7 14h.1',
  layouts:'M3 5h18v12H3z M8 21h8 M12 17v4 M8 5v12',
  rules:'M3 6h13 M20 6h1 M3 12h1 M8 12h13 M3 18h10 M17 18h4 M16 4v4 M8 10v4 M17 16v4',
  widgets:'M3 4h8v7H3z M3 15h8v6H3z M15 15h6v6h-6z M18 3v8 M14 7h8',
  settings:'M12 3l8 3v6c0 4-4 7-8 9-4-2-8-5-8-9V6z M8 12l3 3 5-6',
  help:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0 M9 9a3 3 0 1 1 5 2l-2 2v1 M12 17h.1',
  search:'M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0 M15 15l6 6',
  sun:'M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0 M12 2v2 M12 20v2 M2 12h2 M20 12h2 M5 5l1.5 1.5 M17.5 17.5L19 19 M5 19l1.5-1.5 M17.5 6.5L19 5',
  moon:'M20.5 14.2A9 9 0 0 1 9.8 3.5a9 9 0 1 0 10.7 10.7Z',
  undo:'M8 4 3 9l5 5 M4 9h10a6 6 0 0 1 0 12h-3',
  eye:'M2 12q10-16 20 0-10 16-20 0Z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z',
  hide:'M3 3l18 18 M9 5a11 11 0 0 1 13 7q-1 2.5-3 4 M6 6q-3 2.5-4 6 5 9 14 6 M10 10a3 3 0 0 0 4 4',
  plus:'M12 5v14 M5 12h14',
  check:'M5 12l4 4L19 6',
  studio:'M3 4h18v16H3z M9 4v16 M15 4v16 M3 12h6 M15 12h6',
  folder:'M3 6a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z',
  collect:'M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M17 13v8 M13 17h8',
};
const icon = name => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true"><path d="${icons[name] || icons.panels}"/></svg>`;
const menu = {panels:'面板管理',widgets:'组件中心',theme:'主题与外观',layouts:'布局与历史',rules:'整理规则',settings:'系统与隐私',help:'操作指南'};
let state = {}, current = '', active = '', data = {}, hits = [], cursor = 0, theme = null, tasks = [];
let toastTimer, debounce, themeFrame, editDirty = false;
let editSeq = 0, savingSeq = -1;
function markEdited() {
  if (current!=='panels' || !$('panel-form')) return;
  if (!editDirty || savingSeq===editSeq) post('editing',{id:active});
  editDirty=true;
  editSeq++;
  if ($('unsaved')) $('unsaved').hidden=false;
}
function toast(message, error = false) {
  const el = $('toast');
  clearTimeout(toastTimer);
  el.hidden = false;
  el.className = error ? 'error' : '';
  el.textContent = message;
  toastTimer = setTimeout(() => el.hidden = true, error ? 8000 : 3300);
}
function modal(title, text) {
  $('modal-body').innerHTML = `<h2>${esc(title)}</h2><pre>${esc(text)}</pre>`;
  if (!$('modal').open) $('modal').showModal();
}
function btn(text, act, id = '', style = '', extra = '', glyph = '') {
  return `<button type="button" class="${style}" data-act="${esc(act)}" data-id="${esc(id)}" ${extra}>${glyph?icon(glyph):''}${esc(text)}</button>`;
}
function go(text, target, id = '', style = '', glyph = '') {
  return `<button type="button" class="${style}" data-page="${esc(target)}" data-id="${esc(id)}">${glyph?icon(glyph):''}${esc(text)}</button>`;
}
const head = (title, hint, right = '') => `<header class="head"><div><h1>${esc(title)}</h1><p>${esc(hint)}</p></div><div class="actions">${right}</div></header>`;
const field = (label, content) => `<label class="field"><span>${esc(label)}</span>${content}</label>`;
const input = (id, value = '', placeholder = '', type = 'text', extra = '') =>
  `<input type="${type}" id="${id}" value="${esc(value)}" placeholder="${esc(placeholder)}" ${extra}>`;
const options = (items, selected) => items.map(([v,t]) =>
  `<option value="${esc(v)}"${String(v) === String(selected) ? ' selected' : ''}>${esc(t)}</option>`).join('');
const select = (id, items, selected) => `<select id="${id}">${options(items, selected)}</select>`;
const check = (id, label, value) => `<label class="choice"><input id="${id}" type="checkbox"${checked(value)}>${esc(label)}</label>`;
const empty = message => `<div class="empty">${esc(message)}</div>`;
const note = (message, warn = false) => `<div class="notice${warn ? ' warn' : ''}">${esc(message)}</div>`;
const virtual = p => !p.widget && !p.real_folder;
const panelName = id => state.panels.find(p => p.id === id)?.title || '目标面板不存在';
const pluginName = kind => state.plugins.find(p => 'plugin:' + p.id === kind)?.name || '脚本组件';
const panelKind = p => p.widget ? types[p.widget] || pluginName(p.widget) : p.real_folder ? '真实目录' : '虚拟面板';
const elementId = (prefix, id) => prefix + '-' + id;
const screens = () => state.monitors.map((m,i) => [m.name, `显示器 ${i+1} · ${m.w}×${m.h} · ${Math.round(m.dpi/96*100)}%${m.primary?' · 主屏':''}`]);
const switcher = (key, title, help, checkedValue = state.prefs[key]) =>
  `<label class="switch"><span><strong>${esc(title)}</strong><p>${esc(help)}</p></span><input type="checkbox" data-pref="${key}"${checked(checkedValue)}></label>`;
function renderNav() {
  const tab = ({new:'panels',preview:'rules',rule:'rules'})[current] || current;
  $('nav').innerHTML = Object.entries(menu).map(([id,label]) =>
    `${id==='settings'?'<span class="nav-sep"></span>':''}<button class="${tab===id?'active':''}" data-page="${id}" ${tab===id?'aria-current="page"':''}>
      ${icon(id)}${label}${id==='rules' && state.pending?`<span class="chip">${state.pending}</span>`:''}</button>`).join('');
  const undo = state.undo ? '撤销' + state.undo : '暂无可撤销的操作';
  $('foot').innerHTML = btn(state.hidden?'显示全部面板':'暂时隐藏面板','toggle','','quiet','',state.hidden?'eye':'hide') +
    btn('撤销上一步','undo','','quiet',`title="${esc(undo)}" aria-label="${esc(undo)}"${disabled(!state.undo)}`,'undo');
}
function panelList(id) {
  return `<div class="panel-list" aria-label="我的面板">${state.panels.map(p => `<button data-page="panels" data-id="${esc(p.id)}"
    class="${p.id===id?'active':''}" aria-pressed="${p.id===id}">
    <span class="panel-glyph">${icon(p.widget?'widgets':p.real_folder?'folder':'panels')}<i class="dot" style="background:${hex(p.color || state.look.accent)}"></i></span>
    <span class="grow"><span class="ell">${esc(p.title)}</span><small class="ell" id="${esc(elementId('count',p.id))}">${esc(panelSummary(p))}</small></span>
    </button>`).join('')}</div>`;
}
function panelSummary(p) {
  return panelKind(p) + (p.hidden?' · 已隐藏':p.widget?'':` · ${p.count} 项`) + (p.group ? (p.stacked?' · 堆叠':' · 标签') : '');
}
function placementEditor(p) {
  if (p.positionLocked) return note(state.locked?'布局已锁定。解除全局锁定后可以调整位置。':'位置已锁定。取消锁定并保存后可以调整位置。');
  if (p.group && !p.active) return note('切到此面板后可以一起调整同组面板的位置和尺寸。');
  const m=state.monitors.find(m=>m.name===p.monitor) || state.monitors[0];
  if (!m) return '';
  const unit=n=>Math.round(n*96/m.dpi);
  const fields=[['x','左侧距离',p.x-m.x,0,200000],['y','顶部距离',p.y-m.y,0,200000],
    ['width','宽度',p.width,240,3840],['height','展开高度',p.height,156,2160]];
  return `<section class="placement section stack">
    <div class="between"><h2>位置与尺寸</h2><span class="chip" id="place-summary"></span></div>
    <div class="place-grid">
      <div class="place-stage">
        <div id="place-map" role="group" aria-label="所选屏幕的工作区">
          <div id="place-neighbors"></div>
          <button type="button" id="place-mark" aria-label="拖动调整面板位置，方向键微调，按住 Shift 加速"><i></i></button>
        </div>
      </div>
      <div class="place-fields">${fields.map(([key,title,n,min,max])=>field(title,
        input('place-'+key,Math.max(min,unit(n)),'','number',`data-axis="${key}" min="${min}" max="${max}" step="1" required`))).join('')}</div>
    </div>
    <p id="place-help">拖动蓝色面板或输入逻辑像素。方向键微调，按住 Shift 每次移动 10。${p.group?'整组一起调整。':''}</p>
  </section>`;
}
function placeBounds() {
  const m=state.monitors.find(m=>m.name===val('p-monitor')) || state.monitors[0];
  const sw=Math.max(1,Math.round(m.w*96/m.dpi)), sh=Math.max(1,Math.round(m.h*96/m.dpi));
  const w=Math.min(sw,Math.max(240,number('place-width')||0)), h=Math.min(sh,on('p-fold')?48:Math.max(156,number('place-height')||0));
  const x=Math.max(0,Math.min(sw-w,number('place-x')||0)), y=Math.max(0,Math.min(sh-h,number('place-y')||0));
  return {m,sw,sh,x,y,w,h};
}
function drawPlacement(screensChanged=false) {
  const map=$('place-map');
  if (!map) return;
  const {m,sw,sh,x,y,w,h}=placeBounds();
  if (screensChanged) {
    map.style.aspectRatio=`${sw} / ${sh}`;
    map.style.width=`min(100%, ${Math.round(132*sw/sh)}px)`;
    $('place-neighbors').innerHTML=state.panels.filter(q=>q.monitor===m.name && q.id!==active && !q.hidden && (!q.group || q.active))
      .map(q=>`<i title="${esc(q.title)}" style="left:${100*(q.x-m.x)/m.w}%;top:${100*(q.y-m.y)/m.h}%;width:${100*q.width/m.w}%;height:${100*(q.collapsed?m.dpi/2:q.height)/m.h}%"></i>`).join('');
  }
  Object.assign($('place-mark').style,{left:100*x/sw+'%',top:100*y/sh+'%',width:100*w/sw+'%',height:100*h/sh+'%'});
  $('place-summary').textContent=`${sw} × ${sh} · ${Math.round(m.dpi/96*100)}%`;
  const preset=$('widget-size') && val('widget-size')!=='keep';
  if (preset) $('place-help').textContent='尺寸预设将在保存时生效。手动修改宽高会取消预设。';
  else if (number('place-x')!==x || number('place-y')!==y) $('place-help').textContent='超出屏幕的部分会自动移回工作区，蓝色区域为保存位置。';
  else $('place-help').textContent=$('place-help').dataset.normal;
}
function bindPlacement() {
  const mark=$('place-mark'), map=$('place-map');
  if ($('p-monitor')) $('p-monitor').disabled=!mark;
  if (!mark) return;
  $('place-help').dataset.normal=$('place-help').textContent;
  drawPlacement(true);
  let drag=null;
  const move=(x,y)=>{
    const b=placeBounds();
    $('place-x').value=Math.max(0,Math.min(b.sw-b.w,Math.round(x)));
    $('place-y').value=Math.max(0,Math.min(b.sh-b.h,Math.round(y)));
    markEdited();
    drawPlacement();
  };
  mark.onpointerdown=e=>{
    if (e.button!==0 || !e.isPrimary) return;
    const b=placeBounds(), rect=map.getBoundingClientRect();
    drag={...b,cx:e.clientX,cy:e.clientY,dx:b.sw/Math.max(1,rect.width),dy:b.sh/Math.max(1,rect.height)};
    mark.setPointerCapture(e.pointerId);
  };
  mark.onpointermove=e=>{
    if (drag && mark.hasPointerCapture(e.pointerId)) move(drag.x+(e.clientX-drag.cx)*drag.dx,drag.y+(e.clientY-drag.cy)*drag.dy);
  };
  mark.onpointercancel=()=>{ if (drag) move(drag.x,drag.y); drag=null; };
  mark.onlostpointercapture=()=>{ drag=null; };
  mark.onkeydown=e=>{
    const d={ArrowLeft:[-1,0],ArrowUp:[0,-1],ArrowRight:[1,0],ArrowDown:[0,1]}[e.key];
    if (!d) return;
    e.preventDefault();
    const {x,y}=placeBounds(), step=e.shiftKey?10:1;
    move(x+d[0]*step,y+d[1]*step);
  };
}
function panelsPage() {
  const p = state.panels.find(p => p.id===active) || state.panels[0];
  const title = head('面板管理', `共 ${state.panels.length} 个面板。在桌面拖动标题栏可移动，双击可折叠。`,
    btn('快速收纳桌面','organize','','','','collect')+go('新建面板','new','','primary','plus'));
  if (!p) return title + empty('还没有面板，先创建一个收件箱吧。');
  active = p.id;
  tasks = (p.tasks || []).map(t => ({...t}));
  const tabCandidates = state.panels.filter(q => q.id !== active).map(q => [q.id,q.title]);
  const grouped = p.group ? state.panels.find(q => q.id !== active && q.group === p.group)?.id : '';
  const common = `<div class="grid">
      ${field('面板名称', input('p-title',p.title,'','text','maxlength="64" required'))}
      ${field('所在屏幕',select('p-monitor',screens(),p.monitor))}
      <div class="row">${field('强调色',input('p-color',hex(p.color || state.look.accent),'','color'))}${check('p-auto','跟随全局',!p.color)}</div>
      ${field('不透明度 · 留空跟随全局',input('p-opacity',p.opacity_override,'80 – 255','number','min="80" max="255"'))}
    </div><div class="row">${check('p-lock',p.group?'锁定整组位置':'锁定位置',p.locked)}${check('p-fold','折叠面板',p.collapsed)}</div>${placementEditor(p)}`;
  const fileSettings = p.widget ? '' : `<div class="section stack">
    <div class="grid">
      ${field('视图',select('p-view',[['grid','网格'],['list','列表'],['details','详细信息']],p.view))}
      ${field('排序',select('p-sort',[['name','名称'],['type','类型'],['size','大小'],['modified','修改时间']],p.sort))}
      ${field('图标尺寸 · 留空跟随全局',input('p-icon',p.icon_size,'24 – 96','number','min="24" max="96"'))}
      <div class="stack tight">${check('p-desc','降序',p.descending)}${check('p-thumb','图片缩略图',p.thumbnails)}</div>
    </div>
    <div class="row">${btn('添加文件','pick',active,'slim')}${btn('添加文件夹','pickFolder',active,'slim')}${btn('搜索','filter',active,'slim')}
      ${p.real_folder?btn('打开目录','directory',active,'slim'):btn('清理失效引用','cleanup',active,'slim')}
    </div></div>`;
  const widget = p.widget ? widgetEditor(p) : '';
  const group = !tabCandidates.length ? '' : `<section class="card stack"><div class="between"><h2>组合面板</h2>${p.group?btn('移出组','ungroup',active,'quiet slim'):''}</div>
    ${field('选择另一个面板',select('partner',tabCandidates,grouped))}
    <div class="row">${btn('并成标签页','tabs',active)}${btn('堆叠显示','stack',active)}</div></section>`;
  return title + `<div class="split">${panelList(active)}<div class="stack">
    <form class="card stack" id="panel-form">
      <div class="between"><div class="row"><span class="chip ${p.real_folder?'amber':''}">${esc(panelKind(p))}</span>
        ${p.missing?`<span class="warn">${p.missing} 个引用失效</span>`:''}</div>
        ${btn(p.hidden?'重新显示':'切到此面板','activate',active,'slim')}</div>
      ${p.real_folder?note('真实文件操作会先预览。当前根目录 ' + p.real_folder,true):''}
      ${p.error?note(p.error,true):''}${widget}${common}${fileSettings}
      <div class="section actions panel-save"><small id="unsaved" role="status" hidden>修改未保存</small>
      ${p.hidden?'':btn('隐藏','hidePanel',active,'quiet')}${btn('删除面板','deletePanel',active,'danger')}
      <button class="primary" type="submit" title="Ctrl + S">保存面板</button></div>
    </form>${group}</div></div>`;
}
function taskProgress() {
  if ($('task-progress')) $('task-progress').textContent = tasks.filter(t=>t.done).length+' / '+tasks.length+' 已完成';
}
function taskRows() {
  if (!$('tasks')) return;
  taskProgress();
  const calendar = state.panels.find(p=>p.id===active)?.widget==='calendar';
  $('tasks').innerHTML = tasks.map((t,i) => `<div class="task-entry"><div class="row nowrap">
    <input type="checkbox" aria-label="完成" data-done="${i}"${checked(t.done)}>
    <input value="${esc(t.text)}" aria-label="事项" maxlength="320" data-task="${i}">${btn('移除','removeTask',i,'quiet slim')}</div>
    ${input('due-'+i,localDate(t.due).slice(0,16),'','datetime-local',`aria-label="截止日期" data-due="${i}" ${calendar?'required':''}`)}</div>`).join('');
}
function addTask() {
  const text = val('task-text').trim();
  if (!text) return;
  const due = inputTimestamp('task-due');
  if (state.panels.find(p=>p.id===active)?.widget==='calendar' && !due) { toast('请为日程选择日期与时间',true); return; }
  tasks.push({text,done:false,due});
  markEdited();
  $('task-text').value = '';
  $('task-due').value = '';
  taskRows();
  $('task-text').focus();
}
function savePanel() {
  const next = {id:active,title:val('p-title'),monitor:val('p-monitor'),opacity:number('p-opacity'),color:on('p-auto')?0:rgb('p-color'),
    locked:on('p-lock'),collapsed:on('p-fold'),icon:number('p-icon'),view:val('p-view'),sort:val('p-sort'),
    descending:on('p-desc'),thumbnails:on('p-thumb'),note:val('note'),tasks};
  if (val('task-text').trim()) next.tasks = [...tasks,{text:val('task-text').trim(),done:false,due:inputTimestamp('task-due')}];
  const panel = state.panels.find(p=>p.id===active);
  if ($('place-map')) {
    const changed=all('[data-axis]').filter(el=>el.value!==el.defaultValue);
    if (changed.length || $('p-monitor').selectedIndex!==Array.from($('p-monitor').options).findIndex(o=>o.defaultSelected)) {
      next.geometry=Object.fromEntries(changed.map(el=>[el.dataset.axis,Number(el.value)]));
    }
  }
  if (panel?.widget) {
    try { next.options = readWidget(panel); next.size = val('widget-size'); }
    catch (e) { toast(e.message,true); return; }
  }
  next.editSeq=editSeq;
  savingSeq=editSeq;
  post('editPanel',next);
}
function newPage() {
  const list = [['virtual','虚拟面板'],['folder','真实目录 / 云盘文件夹'],['onedrive','本机 OneDrive 根目录'],
    ...Object.entries(types),...state.plugins.map(p => ['plugin:'+p.id,p.name+' · 脚本'])];
  const mode = active || 'virtual';
  return head('新建面板','选择收纳方式，随后可以继续编辑外观和内容。',go('返回面板','panels')) +
    `<form id="new-form" class="card stack">
      ${field('类型',select('mode',list,mode))}
      ${field('面板名称',input('new-title',mode==='virtual'?'新面板':list.find(x=>x[0]===mode)?.[1]||'新面板','','text','required maxlength="64"'))}
      <div id="folder-picker" hidden><div class="row nowrap">${input('folder','','本地目录或云盘客户端的同步目录')}${btn('浏览…','folder','folder')}</div></div>
      ${field('创建位置',select('new-monitor',screens(),''))}
      <div id="new-size-row" hidden>${field('组件尺寸',sizeSelect('new-size',false))}</div>
      <div id="mode-info" class="notice"></div>
      <div class="actions"><button type="submit" class="primary">创建面板</button></div>
    </form>`;
}
function explainMode(reset) {
  const mode = val('mode');
  const folder = mode==='folder' || mode==='onedrive';
  $('folder-picker').hidden = mode!=='folder';
  $('new-size-row').hidden = !types[mode];
  $('mode-info').className = 'notice' + (folder?' warn':'');
  $('mode-info').textContent = mode==='virtual' ? '推荐。仅记录引用，原文件继续保留在原来的位置。' :
    folder ? '会展示实际文件夹内容。拖入时先预览移动，按住 Ctrl 拖入可复制。云盘文件由本机同步客户端提供。' :
    catalog[mode]?.[1] || '从面板菜单可编辑标题、外观和内容。';
  if (reset) $('new-title').value = mode==='virtual'?'新面板':mode==='folder'?'文件夹':mode==='onedrive'?'OneDrive':types[mode]||pluginName(mode);
}

const looks = {'light-glass':'冰川白','dark-glass':'极简黑曜',aurora:'极光渐变',clear:'无界透明',anime:'二次元',minimal:'纯色极简'};
const ranges = [
  ['opacity','不透明度',80,255],['radius','圆角',0,32],['border','边框',0,4],
  ['shadow','阴影',0,24],['title_size','标题大小',12,22],['icon_size','图标尺寸',24,96],
];
function units(k,n) { return k==='opacity' ? Math.round(n/255*100)+'%' : n+' px'; }
function workspaceMode(dark) {
  const mode = dark ? 'dark' : 'light';
  document.documentElement.dataset.mode = mode;
  for (const button of all('[data-act="workspaceMode"]')) {
    button.setAttribute('aria-pressed',String(button.dataset.id===mode));
  }
}
function themePage() {
  if (!theme) theme = {...state.look};
  const cards = Object.entries(looks).map(([key,title]) =>
    `<button class="theme-tile ${theme.theme===key?'selected':''}" data-act="themePreset" data-id="${key}" aria-pressed="${theme.theme===key}">
      <span class="swatch ${key}"><i><b></b><b></b><b></b></i></span>
      <span class="between">${title}${theme.theme===key?icon('check'):''}</span></button>`).join('');
  const sliders = ranges.map(([key,title,min,max]) =>
    `<label class="field"><span class="between">${title}<output id="out-${key}" class="rangeoutput">${units(key,theme[key])}</output></span>
    <input id="look-${key}" type="range" min="${min}" max="${max}" value="${theme[key]}"></label>`).join('');
  return head('主题与外观','工作区和桌面面板可以使用不同的配色。',
    btn('导入主题','importTheme') + btn('导出主题','exportTheme')) +
    `<div class="stack">
      <section class="card mode-row between">
        <div><h2>工作区配色</h2><p>用于设置和搜索窗口，切换后自动保存。</p></div>
        <div class="mode-switch" role="group" aria-label="工作区配色">
          ${btn('浅色','workspaceMode','light','',`aria-pressed="${!state.prefs.workspace_dark}"`,'sun')}
          ${btn('深色','workspaceMode','dark','',`aria-pressed="${!!state.prefs.workspace_dark}"`,'moon')}
        </div>
      </section>
      <div class="theme-heading"><h2>桌面面板</h2><p>选择主题后在桌面预览，点击「保存外观」生效。</p></div>
      <section class="grid three">${cards}</section>
      <section class="card stack" id="look-fields">
        <h2>材质和排版</h2><div class="grid">${sliders}</div>
        <div class="section grid">
          ${field('字体',input('font',theme.font,'Microsoft YaHei UI','text','maxlength="64" list="fonts"'))}
          <datalist id="fonts"><option>Microsoft YaHei UI</option><option>Segoe UI</option><option>Microsoft YaHei</option><option>SimSun</option></datalist>
          ${field('默认强调色',input('accent',hex(theme.accent),'','color'))}
        </div>
        <div class="section stack">
          ${switcher('auto_contrast','跟随壁纸明暗','根据面板覆盖的壁纸区域选择文字和背景。',theme.auto_contrast)}
          ${switcher('auto_accent','提取壁纸颜色','替换跟随全局配色的面板强调色。',theme.auto_accent)}
          ${switcher('motion','界面动效','开启悬停放大、翻页动画、封面旋转与相册淡入。',theme.motion)}
          ${theme.theme==='anime'?pickLine('theme-bg','本地背景图',theme.background,'file','选择 JPG、PNG、WEBP 等本机图片'):''}
          ${theme.theme==='clear'?note('无界透明会隐藏底色、阴影和边框，保留文字与操作区域。'):''}
        </div>
      </section>
      ${state.hidden?note('目前全部面板已隐藏，显示面板后可查看桌面上的实际效果。'):''}
      <footer class="between sticky">${btn('恢复默认值','themeDefault','','quiet')}<div class="actions">
      ${btn('取消调整','themeReset')}${btn('保存外观','saveTheme','','primary')}</div></footer>
    </div>`;
}
function updateTheme() {
  for (const [key] of ranges) {
    theme[key] = number('look-'+key);
    $('out-'+key).textContent = units(key, theme[key]);
  }
  theme.font = val('font') || state.defaults.font;
  theme.accent = rgb('accent');
  theme.auto_contrast = document.querySelector('[data-pref="auto_contrast"]').checked;
  theme.auto_accent = document.querySelector('[data-pref="auto_accent"]').checked;
  theme.motion = document.querySelector('[data-pref="motion"]').checked;
  if ($('theme-bg')) theme.background = val('theme-bg').trim();
  cancelAnimationFrame(themeFrame);
  themeFrame = requestAnimationFrame(() => {
    if (current==='theme') post('previewTheme',{look:theme});
  });
}
function displayTheme(value) {
  theme = {...value};
  render(true);
  post('previewTheme',{look:theme});
}
const templates = [
  ['studio','留白桌面',[[5,8,24,22],[5,35,24,26],[5,66,24,25],[71,8,24,24],[71,37,24,26],[71,68,24,23],[35,68,30,23]]],
  ['work','极简工作区',[[6,10,28,68],[65,10,28,32],[65,47,28,26],[65,78,28,12]]],
  ['project','项目资料',[[6,9,42,37],[52,9,42,37],[6,54,42,37],[52,54,42,37]]],
  ['write','写作',[[68,10,26,14],[6,10,26,43],[68,31,26,42],[6,59,26,14]]],
  ['focus','专注收件箱',[[65,11,28,26]]],
  ['multi','多显示器',[[6,13,14,48],[28,13,14,31],[49,4,1,92],[56,13,14,52],[79,13,14,28]]]
];
function layoutRows(list, history) {
  if (!list.length) return empty(history?'布局变化后会在这里保留历史版本。':'还没有保存命名布局。');
  return list.map(l => `<div class="entry">
    <div class="grow"><h3>${esc(l.name)} ${!history && l.id===state.active?'<span class="chip">当前项目</span>':''}</h3>
    <p>${esc(date(l.saved))} · ${l.count} 个面板 · ${l.screens} 块屏幕</p></div>
    <div class="actions">${history?btn('还原版本','restore',l.id):btn('切换','loadLayout',l.id)+btn('删除','deleteLayout',l.id,'quiet slim')}</div>
    </div>`).join('');
}
function layoutsPage() {
  const presets = templates.map(([key,label,blocks]) => `<button class="template" data-act="template" data-id="${key}">
    <span class="mini">${blocks.map(([x,y,w,h]) => `<i style="left:${x}%;top:${y}%;width:${w}%;height:${h}%"></i>`).join('')}</span>${label}</button>`).join('');
  const binding = state.prefs.desktops[state.desktopId] || '';
  const activeName = state.layouts.find(l=>l.id===state.active)?.name || '';
  return head('布局与历史','布局包含面板、外观与文件引用。恢复布局不会移动文件。',btn('导入布局','importLayout')+btn('导出当前','exportLayout')) +
    `<div class="stack">
      <section class="card stack"><div class="between"><h2>快速排布</h2>${btn(state.locked?'解锁布局':'锁定布局','lockAll','','slim')}</div>
        <div class="grid three">${presets}</div><p>按当前工作区和缩放比例排布。切换已保存布局后，自动规则会暂停。</p>
      </section>
      <section class="card stack"><h2>项目布局</h2>
        <form id="layout-form" class="row nowrap">${input('layout-name',activeName,'例如，期末阅卷','text','maxlength="80" required')}
        <button type="submit" class="primary">保存当前</button></form>
        <div>${layoutRows(state.layouts,false)}</div>
      </section>
      <section class="card stack"><h2>虚拟桌面联动</h2>
        <p>回到此 Windows 虚拟桌面时载入关联布局。本次运行中优先恢复该桌面的临时调整。</p>
        <div class="path">${esc(state.desktopId || '未能识别当前虚拟桌面，请切回一个普通应用再打开本页。')}</div>
        <div class="row nowrap">${select('binding',[['','不绑定'],...state.layouts.map(l=>[l.id,l.name])],binding)}
          ${btn('保存绑定','bind','','',disabled(!state.desktopId))}</div>
      </section>
      <section class="card stack"><div class="between"><h2>跨设备同步</h2>${go('设置同步目录','settings','','quiet slim')}</div>
        ${state.prefs.sync_folder?`<div class="path">${esc(state.prefs.sync_folder)}</div>
          <p>命名布局会写入独立版本，其他设备的记录由你选择导入。</p><div>${btn('查看共享版本','remote')}</div><div id="remote-files"></div>`:
          '<p>尚未开启。可使用本机云盘客户端或两台电脑都能访问的共享目录。</p>'}
      </section>
      <details class="card"><summary>布局时间线 · ${state.timeline.length} / 40</summary>
        <p>记录每次变更之前的布局，按时间从近到远排列。</p><div>${layoutRows(state.timeline,true)}</div>
      </details>
    </div>`;
}
function remoteFiles(files) {
  if (!$('remote-files')) return;
  $('remote-files').innerHTML = files.length ? files.map(v=>`<div class="entry"><div class="grow"><h3>${esc(v.name)}</h3>
    <p>${esc(date(v.saved))} · ${v.count} 个面板</p><div class="path">${esc(v.file)}</div></div>${btn('导入版本','pull',v.index)}</div>`).join('') :
    empty('共享目录中没有可用版本。');
}

function ruleTarget(r) {
  if (r.action==='virtual-panel') return panelName(r.target_panel_id);
  if (r.action==='real-folder') return r.target_path || '未选择目录';
  if (r.action==='tag') return r.tag || '未设置标签';
  return '';
}
function ruleSummary(r) {
  const c = r.condition || {};
  const parts = [c.only_files?'仅文件':c.only_folders?'仅文件夹':'', (c.extensions || []).join(' / '), c.name_contains, c.pattern,
    c.folder_contains, c.shortcut_target_contains, c.min_size!=null || c.max_size!=null?'大小限制':'',
    c.created_after || c.created_before?'创建时间':'', c.modified_after || c.modified_before?'修改时间':''];
  return parts.filter(Boolean).join(' · ') || '匹配全部项目';
}
function rulesPage() {
  const rules = state.rules.map((r,i) => `<div class="entry">
      <div class="grow"><h3>${esc(r.name)} <span class="chip">${r.enabled?'启用':'停用'}</span></h3>
        <p>${esc(ruleSummary(r))}</p><p>${esc(kinds[r.action])} ${esc(ruleTarget(r))}${r.require_confirmation?' · 需要确认':''}</p></div>
      <div class="actions">${btn('↑','upRule',r.id,'quiet slim',disabled(i===0))}${btn('↓','downRule',r.id,'quiet slim',disabled(i===state.rules.length-1))}
        ${btn(r.enabled?'停用':'启用','ruleToggle',r.id,'slim')}${go('编辑','rule',r.id,'slim')}${btn('删除','deleteRule',r.id,'quiet slim')}</div>
    </div>`).join('');
  return head('整理规则','预览桌面文件的归类结果，再决定是否开启自动整理。',go('新建规则','rule','','primary','plus')) +
    `<div class="stack">
      <section class="card stack">
        <div class="between"><h2>新文件自动整理</h2><span class="chip">${state.automatic?'运行中':'已暂停'}</span></div>
        <p>所有条件同时满足时规则生效。多条规则命中、真实移动和需确认的项目会进入待确认列表。</p>
        <div class="row">${btn('预览规则','rulesPreview','','primary')}${state.automatic?btn('暂停整理','pauseRules'):''}
          ${btn('待确认 · '+state.pending,'pending')}</div>
      </section>
      <section class="card between suggestion">
        <div class="grow"><h2>本地分类建议</h2>
          <p>根据文件名、扩展名和你已有的分类推荐面板，不读取文件正文。勾选并确认后只添加引用。</p>
        </div>
        ${btn('查看建议','suggest','','','','collect')}
      </section>
      <section class="card stack"><div class="between"><h2>我的规则</h2><div class="actions">
        ${btn('导入','importRules','','slim')}${btn('导出','exportRules','','slim')}</div></div>
        <div>${rules || empty('例如，把新出现的 .lnk 快捷方式放入常用软件。')}</div>
      </section>
    </div>`;
}
function localDate(n) {
  if (n==null) return '';
  const t = new Date(n*1000);
  return new Date(t.getTime()-t.getTimezoneOffset()*60000).toISOString().slice(0,19);
}
function ruleEditor() {
  const r = state.rules.find(a=>a.id===active) || {action:'virtual-panel',condition:{},enabled:true};
  const c = r.condition;
  const dests = state.panels.filter(virtual).map(p=>[p.id,p.title]);
  if (r.target_panel_id && !dests.some(([id])=>id===r.target_panel_id)) dests.unshift([r.target_panel_id,'原目标已不存在']);
  const dates = [['created_after','创建时间起'],['created_before','创建时间止'],['modified_after','修改时间起'],['modified_before','修改时间止']];
  return head(active?'编辑规则':'新建规则','空白条件表示不限。修改任意规则后需要重新预览。',go('返回','rules')) +
    `<form id="rule-form" class="stack">
      <section class="card stack">
        ${field('规则名称',input('r-name',r.name,'例如，收集阅卷文档','text','maxlength="80" required'))}
        <div class="grid">
          ${field('项目类型',select('r-type',[['both','文件及文件夹'],['files','仅文件'],['folders','仅文件夹']],c.only_files?'files':c.only_folders?'folders':'both'))}
          ${field('扩展名 · 逗号分隔',input('extensions',(c.extensions || []).join(', '),'docx, pdf, xlsx'))}
          ${field('文件名包含',input('name_contains',c.name_contains,'阅卷'))}
          ${field('文件名通配符',input('pattern',c.pattern,'*试卷?.pdf','text','maxlength="256"'))}
          ${field('所在目录包含',input('folder_contains',c.folder_contains,'Desktop'))}
          ${field('快捷方式目标包含',input('shortcut_target_contains',c.shortcut_target_contains,'Code.exe'))}
        </div>
        <details ${['min_size','max_size',...dates.map(d=>d[0])].some(k=>c[k]!=null)?'open':''}>
          <summary>大小和时间范围</summary><div class="grid">
          ${field('最小字节数',input('min_size',c.min_size,'0','number','min="0"'))}
          ${field('最大字节数',input('max_size',c.max_size,'不限','number','min="0"'))}
          ${dates.map(([key,label])=>field(label,input(key,localDate(c[key]),'','datetime-local','step="1"'))).join('')}
          </div>
        </details>
      </section>
      <section class="card stack"><h2>满足时执行</h2>${field('操作',select('rule-action',Object.entries(kinds),r.action))}
        <div id="virtual-target">${field('虚拟面板',select('target_panel_id',dests,r.target_panel_id))}</div>
        <div id="real-target" class="stack tight"><div class="row nowrap">${input('target_path',r.target_path,'选择实际目录')}${btn('浏览…','folder','target_path')}</div>
          ${note('真实文件移动始终需要确认。',true)}</div>
        <div id="tag-target">${field('标签',input('r-tag',r.tag,'例如，待审核'))}</div>
        <div class="row">${check('r-enabled','启用这条规则',r.enabled)}${check('r-confirm','自动整理时需要确认',r.require_confirmation)}</div>
      </section><div class="actions">${go('取消','rules')}<button class="primary" type="submit">保存规则</button></div>
    </form>`;
}
function ruleFields() {
  const action = val('rule-action');
  $('virtual-target').hidden = !['virtual-panel','tag'].includes(action);
  $('real-target').hidden = action!=='real-folder';
  $('tag-target').hidden = action!=='tag';
}
function saveRule() {
  const c = {only_files:val('r-type')==='files',only_folders:val('r-type')==='folders',
    extensions:val('extensions').split(/[,，、\s;；]+/).filter(Boolean).map(v=>v.replace(/^\./,'').toLowerCase()),
    min_size:number('min_size'),max_size:number('max_size')};
  for (const k of ['name_contains','pattern','folder_contains','shortcut_target_contains']) c[k] = val(k).trim() || null;
  for (const k of ['created_after','created_before','modified_after','modified_before']) c[k] = val(k)?Math.floor(new Date(val(k)).getTime()/1000):null;
  const action = val('rule-action');
  const rule = {id:active,name:val('r-name').trim(),enabled:on('r-enabled'),condition:c,action,require_confirmation:on('r-confirm'),
    target_panel_id:['virtual-panel','tag'].includes(action) ? val('target_panel_id') || null : null,
    target_path:action==='real-folder'?val('target_path').trim():null,tag:action==='tag'?val('r-tag').trim():null};
  post('saveRule',{rule});
}

function previewPage() {
  const plans = data.plans || [];
  const conflicts = plans.filter(r=>r.conflict).length;
  const disk = plans.filter(r=>['move','copy','delete','rename'].includes(r.action)).length;
  const hasRules = data.kind==='rules' && state.rules.some(r=>r.enabled);
  const allowTargets = ['rules','pending','suggest','organize'].includes(data.kind);
  const panels = state.panels.filter(virtual).map(p=>['panel:'+p.id,'引用到 '+p.title]);
  const items = plans.map((r,i)=>{
    const choices = r.conflict ? [['skip','跳过'],['rename','自动改名'],['replace','覆盖并保留原件']] : [['apply',actions[r.action] || '应用'],['skip','跳过']];
    if (allowTargets) choices.push(...panels);
    if (data.kind==='pending') choices.push(['ignore','移出待确认列表']);
    const auto = !r.conflict && !r.review && !['ignore','delete','review'].includes(r.action);
    const badge = r.conflict?'同名冲突':r.review?'需确认':actions[r.action];
    return `<article class="card tight preview ${r.conflict?'conflict':''}">
      <input type="checkbox" id="choose-${i}" class="plan-choice" aria-label="选择第 ${i+1} 项"${checked(auto)}>
      <div class="grow"><label for="choose-${i}"><span class="chip ${r.conflict||r.review?'amber':''}">${esc(badge)}</span>
        <small>${esc(r.reason)} ${r.score!=null?` · 相对得分 ${r.score}%`:''}</small></label>
        <div class="path">${esc(r.source)}</div><div class="path">↳ ${esc(actions[r.action])} · ${esc(r.target)}</div>
      </div>
      <div class="stack tight">${select('decision-'+i,choices,r.conflict?'skip':'apply')}</div>
    </article>`;
  }).join('');
  const help = data.kind==='organize' ? '只为尚未收纳的项目建立引用，保留原文件。软件、近期文档和压缩资料各自归类，其他项目进入收件箱。可在每行更换面板。' :
    data.kind==='suggest' ? '按文件名和扩展名推算，分数仅表示各面板的相对匹配程度。勾选并确认后，原文件仍留在原处。' :
    data.kind==='pending'?'可改为引用到指定面板，或将项目移出待确认列表。':'仅执行勾选的项目。目标已存在时，默认跳过。';
  const emptyHint = data.kind==='rules' ? (hasRules?'目前桌面上没有命中的文件。':'请先新建或启用一条规则。') :
    data.kind==='pending'?'没有待确认的文件。':data.kind==='organize'?'当前可见的桌面项目都已收纳。':'暂无建议。可以先手动把几份同类文件放进面板。';
  const cancel = data.kind==='organize' ? go('返回面板','panels') : allowTargets ? go('返回规则','rules') : btn('取消','close');
  return head(data.label,`共 ${plans.length} 项，${disk} 项涉及实际文件，${conflicts} 项冲突`,cancel) +
    `<div class="stack">${note(help,conflicts>0)}
      <div class="between"><div class="row">${plans.length?btn('全选无冲突项','selectPlans','','slim')+btn('全不选','clearPlans','','slim'):''}</div>
      ${data.kind==='pending' && plans.length?btn('清空待确认','clearPending','','quiet slim'):''}</div>
      ${items || empty(emptyHint)}
      <div class="sticky stack tight">
        ${hasRules?check('auto-rules','开启新文件自动整理，仅自动添加引用、标签或标记待确认',state.automatic):''}
        <div class="between"><small id="summary"></small><div class="actions">${btn('取消','close')}${btn('确认应用','apply','','primary','id="apply"')}</div></div>
      </div>
    </div>`;
}
function choices() {
  const out = [];
  for (let i=0; i<data.plans.length; i++) {
    if (!on('choose-'+i)) continue;
    const d = val('decision-'+i);
    if (d==='skip') continue;
    out.push({row:i,choice:d.startsWith('panel:')?'apply':d,panel:d.startsWith('panel:')?d.slice(6):''});
  }
  return out;
}
function planSummary() {
  const list = choices();
  $('summary').textContent = `本次将执行 ${list.length} 项`;
  $('apply').disabled = list.length===0 && !on('auto-rules');
}
function searchPage() {
  const placeholder = active ? '在“'+panelName(active)+'”内查找…' : '搜索文件、应用或标签，空格分隔关键词…';
  const more = state.prefs.everything_exe ? btn('Everything ↗','everything','','slim','title="在 Everything 窗口中继续搜索 · Alt + Enter"') : '';
  return `<section class="search-layout">
    <div class="search-control">${icon('search')}${input('query',data.q,placeholder,'search','autocomplete="off" maxlength="256"')}
    ${active?btn('保留筛选','setFilter',active,'slim'):more}${btn('Esc','close','','quiet slim')}</div>
    <div class="between"><small id="hit-count">正在查找…</small><small>↑ ↓ 选择　Enter 打开　Ctrl + Enter 定位</small></div>
    <div id="results" role="listbox"></div><div id="detail" class="path"></div>
  </section>`;
}
function renderHits(msg) {
  if (current!=='search' || msg.q!==val('query')) return;
  const last = hits[cursor];
  hits = msg.hits;
  cursor = last ? Math.max(0,hits.findIndex(h=>h.path===last.path && h.panel===last.panel)) : 0;
  $('hit-count').textContent = (active?'面板内':'全部来源')+' · '+hits.length+' 项'+(msg.warning?' · '+msg.warning:'');
  $('results').innerHTML = hits.map((h,i)=>{
    const parts = h.title.split('.');
    const ext = !h.path?'面板':h.detail==='文件夹'?'目录':parts.length>1?parts.pop().slice(0,4).toUpperCase():'文件';
    const kind=!h.path?'panel':h.detail==='文件夹'?'folder':/^(DOCX?|RTF)$/.test(ext)?'word':/^(XLSX?|CSV)$/.test(ext)?'sheet':
      /^(PPTX?|PDF)$/.test(ext)?'slide':/^(JPG|JPEG|PNG|GIF|WEBP)$/.test(ext)?'image':'';
    return `<div class="hit" role="option" data-hit="${i}">
      <div class="tile ${kind}">${kind==='panel'?icon('panels'):kind==='folder'?icon('folder'):esc(ext)}</div><div class="grow">
        <div class="ell">${esc(h.title)}</div><small class="ell">${esc(h.subtitle)} · ${esc(h.detail)}</small></div>
      ${h.path?btn(h.favorite?'★':'☆','favorite',i,h.favorite?'selected':'quiet','title="收藏或取消收藏"') +
        btn(h.pinned?'已固定':'固定','pin',i,h.pinned?'selected':'quiet','title="固定在所属虚拟面板或收件箱"'):''}
    </div>`;
  }).join('') || empty(active?'没有匹配的文件，试试其他名称或标签。':'没有找到匹配项目。');
  selectHit(cursor);
}
function selectHit(i) {
  cursor = Math.min(Math.max(0,i),Math.max(0,hits.length-1));
  all('.hit').forEach((el,n)=>{
    el.classList.toggle('active',n===cursor);
    el.setAttribute('aria-selected',String(n===cursor));
    if (n===cursor) el.scrollIntoView({block:'nearest'});
  });
  const h = hits[cursor];
  $('detail').textContent = h ? (h.path || h.title)+'  ·  '+h.detail : '';
}
function runHit(n,action='open') {
  const hit = hits[n];
  if (!hit) return;
  if (!hit.path) post('activate',{id:hit.panel,reveal:true});
  else post(action,{id:hit.panel || '',path:hit.path,single:true});
}
function editTextPage() {
  const rename = current==='rename';
  return head(rename?'重命名文件':'编辑标签',rename?'将先预览实际路径，确认后才改名。':'留空可清除标签。') +
    `<form id="text-form" class="card stack"><div class="path">${esc(data.path)}</div>
      ${field(rename?'新的文件名':'标签内容',input('text-value',data.value,'','text',rename?'required maxlength="255"':'maxlength="50"'))}
      <div class="actions">${btn('取消','close')}<button type="submit" class="primary">${rename?'查看预览':'保存标签'}</button></div>
    </form>`;
}
function sendPage() {
  const targets = state.panels.filter(p=>!p.widget);
  return head('发送到桌面分区',`已选择 ${data.paths.length} 项。选择虚拟面板可保留原路径。`,btn('取消','close')) +
    `<div class="stack"><div class="card tight path" style="overflow:auto;max-height:130px">${esc(data.paths.join('\n'))}</div>
      ${check('send-copy','发送到真实目录时复制文件，保留原件',true)}
      <div class="grid">${targets.map(p=>`<button class="card" data-act="receive" data-id="${esc(p.id)}">
      <i class="dot" style="background:${hex(p.color || state.look.accent)}"></i><span class="ell">${esc(p.title)}</span>
      <small>${p.real_folder?'先预览':'仅引用'}</small></button>`).join('') || empty('请先在托盘菜单中新建文件面板。')}</div>
    </div>`;
}

function widgetsPage() {
  return head('组件中心',`${Object.keys(catalog).length} 种内置组件。卡片为样式预览，添加后可单独设置。`,
    go('布局模板','layouts','','','layouts')+btn('应用留白桌面','template','studio','primary','','studio')) +
    `<div class="stack catalog">${catalogPage()}
      <section id="script-catalog" class="card stack"><div class="between"><h2>本地脚本组件</h2>${btn('导入脚本包','pluginInstall')}</div>
        ${note('只安装可信脚本。脚本在 Web Worker 中执行，接收本机时间并返回纯文本。页面不提供系统命令或文件读取接口。',true)}
        <div>${state.plugins.map(p=>`<div class="entry" data-plugin="${esc(p.name+' '+p.id)}">
          <div class="grow"><h3>${esc(p.name)}</h3><p>${esc(p.id)} · ${p.enabled?'已启用':'已停用'}</p></div><div class="actions">
          ${btn('查看源码','pluginSource',p.id,'slim')}${btn(p.enabled?'停用':'启用','pluginEnable',p.id,'slim')}
          ${go('添加到桌面','new','plugin:'+p.id,'slim')}${btn('移除','pluginDelete',p.id,'quiet slim')}</div></div>`).join('') || empty('还没有导入脚本包。')}</div>
        <details><summary>脚本包格式</summary>
          <p>保存为 UTF-8 JSON。source 是函数体，now 是本地 Unix 时间戳，单位为毫秒。</p>
          <pre>${esc(JSON.stringify({id:'weekday',name:'今天星期几',source:"return new Date(now).toLocaleDateString('zh-CN', { weekday: 'long' })"},null,2))}</pre>
        </details>
      </section></div>`;
}
function updatePanel() {
  const u=state.update;
  const checking=u.phase==='checking', downloading=u.phase==='downloading', ready=u.phase==='ready';
  const available=!!u.latest, busy=checking || downloading;
  const action=ready?btn('重启安装','installUpdate','','primary slim'):
    available && u.installed && !busy?btn('下载更新','downloadUpdate','','primary slim'):'';
  const status=checking?'正在连接 GitHub…':downloading?'正在下载并校验更新包…':u.message ||
    (u.checked?'最近检查于 '+date(u.checked):'可在这里检查 GitHub 上的正式版本。');
  return `<div class="between"><div class="row">
      <span class="release-logo logo" aria-hidden="true"><b></b><b></b><b></b></span>
      <div><h2>桌面整理器 <span class="release-version">v${esc(u.version)}</span></h2>
      <small>Windows x64 · ${u.installed?'安装版':'独立运行'}</small></div>
    </div><div class="actions">${btn('发布页 ↗','releases','','quiet slim')}
        ${btn(checking?'检查中…':'检查更新','checkUpdate','','slim',disabled(busy))}${action}</div></div>
    <p role="status">${esc(status)}</p>
    ${downloading?`<div class="release-progress"><progress value="${u.progress}" max="100" aria-label="下载进度"></progress><span>${u.progress}%</span></div>`:''}
    ${available?`<div class="release-info"><strong>v${esc(u.latest)} · ${(u.bytes/1048576).toFixed(1)} MB</strong>
        <small> · 清单已验签</small>${u.notes?`<p>${esc(u.notes)}</p>`:''}</div>`:''}
    ${u.installed?switcher('auto_update','自动检查更新','每天从 GitHub 检查一次正式版，下载和重启安装都由你确认。'):
      '<p>当前为独立运行模式。通过发布页的 Setup.exe 安装后，可开启自动检查并在这里升级。</p>'}`;
}
function settingsPage() {
  function folder(key,title,desc) {
    return `<div class="stack tight"><div class="between"><h3>${title}</h3>
      <div class="actions">${state.prefs[key]?btn('停用','clearPref',key,'quiet slim'):''}${btn('选择目录…','pickPref',key,'slim')}</div>
      </div><p>${desc}</p><div class="path">${esc(state.prefs[key] || '未开启')}</div></div>`;
  }
  return head('系统与隐私','基础功能离线运行。以下系统集成仅对当前 Windows 用户生效。') +
    `<div class="stack">
      <section class="card stack" id="release-panel" aria-label="版本与更新">${updatePanel()}</section>
      <section class="card stack">
        ${switcher('startup','登录时启动','使用当前应用所在位置注册开机启动。')}
        ${switcher('explorer','资源管理器右键菜单','在文件和文件夹的菜单添加“发送到桌面分区”。Windows 11 可在“显示更多选项”中查找。')}
        ${switcher('hide_managed','临时隐藏已收纳的桌面图标','只处理可以唯一识别的图标，隐藏全部面板或退出时恢复。')}
        ${switcher('double_click_hide','双击空白桌面切换显示','仅检查落在原生桌面上的鼠标左键。')}
        ${switcher('widget_menu','桌面右键添加组件','向桌面空白处的菜单添加入口。Windows 11 可能在“显示更多选项”中。')}
        <label class="field"><span class="between">吸附距离 <output id="snap-value">${state.prefs.snap_distance} px</output></span>
          <input type="range" min="0" max="40" value="${state.prefs.snap_distance}" id="snap"></label>
      </section>
      <section class="card stack"><h2>组件与隐私</h2>
        ${switcher('weather','联网天气','只使用手动选择的城市或坐标，向 Open-Meteo 查询天气和空气质量。本机保留预报缓存。')}
        ${switcher('clipboard','允许剪贴板组件显示文本','展开时读取当前文本，默认预览前 512 个 UTF-16 单元。请留意屏幕共享时的隐私。')}
        ${switcher('clipboard_history','暂存剪贴板历史和收藏','最近 30 条文本，仅在内存，退出或关闭权限会清空。启用后同时允许读取当前文本。')}
        ${switcher('usage','统计应用使用时长','工作统计组件展开时，按前台进程文件名统计活跃时间，保留最近 31 个记录日。')}
        ${switcher('windows_recent','允许显示 Windows 最近访问','只有选择这个来源并展开最近文件组件时才读取，列表仅保存在内存中。')}
        <div class="row">${btn('清空组件剪贴板','clearClips','','slim')}${btn('清空使用时长','clearUsage','','slim')}
          ${btn('关闭天气并清空缓存','clearWeather','','slim')}</div>
      </section>
      <section class="card stack"><h2>可选数据来源</h2>
        ${folder('index_folder','Windows Search','仅在指定目录内查询 Windows 已建立的索引。停用后仍可搜索桌面、应用和面板。')}
        <div class="section stack tight"><div class="between"><h3>Everything 全盘搜索</h3><div class="actions">
          ${state.prefs.everything_exe?btn('停用','clearPref','everything_exe','quiet slim'):''}${btn('选择程序…','pickPref','everything_exe','slim')}</div></div>
          <p>选择本机已安装的 Everything.exe。全局搜索时点 Everything 或按 Alt + Enter，在它的窗口查看结果。仅主动调用时传入关键词。</p>
          <div class="path">${esc(state.prefs.everything_exe || '未开启')}</div></div>
        <div class="section">${folder('sync_folder','跨设备布局目录','布局包含文件路径、便签、日程、组件城市和启动参数，请使用可信目录并避免保存敏感参数。')}</div>
      </section>
      <section class="card stack"><h2>本机数据与恢复</h2>
        <div class="stack tight"><div class="between"><h3>配置与布局</h3>${btn('打开配置目录','openConfig','','slim')}</div>
          <div class="path">${esc(state.folder)}</div><p>面板、便签、路径及历史以明文 JSON 保存。配置保留上一次备份。</p></div>
        <div class="section stack tight"><div class="between"><h3>缓存、操作记录与恢复副本</h3>${btn('打开本机目录','openLocal','','slim')}</div>
          <div class="path">${esc(state.localFolder)}</div><p>恢复区可能包含实际文件。其他盘的副本会保存在相关目录下的 .RustDesktopOrganizer-Recovery，仍需撤销时请勿清理。</p></div>
        ${state.recovery?note('发现未完成的文件操作，自动整理已暂停。请先查看恢复记录。',true)+btn('恢复未完成操作','recover','','primary'):''}
        ${state.unavailable.length?note('不可用的入口 · '+state.unavailable.join(' / '),true):''}
        ${state.notice?note(state.notice):''}
      </section>
    </div>`;
}
function helpPage() {
  const keys = [
    ['Ctrl + Alt + Space','打开全局搜索'],['Ctrl + Alt + H','隐藏或显示面板'],['Ctrl + Alt + N','新建面板'],['Ctrl + Alt + Z','撤销上一步'],
    ['Ctrl + F','筛选当前面板'],['Ctrl + Tab','切换同组面板'],['Enter / Ctrl + Enter','打开文件 / 打开所在位置'],
    ['Ctrl + A / C / X / V','全选、复制、剪切、粘贴'],['Ctrl / Shift + 单击','多选或连续选择'],['F2 / F5','重命名 / 重新读取文件'],
    ['Ctrl + Shift + C','复制所选文件的完整路径'],['Ctrl + S','保存当前面板设置'],['Alt + Enter','全局搜索中用已配置的 Everything 继续查找'],
    ['Delete','虚拟面板移除引用，真实目录预览删除'],['Backspace','返回上一级目录'],['Esc','取消拖动、清除筛选或关闭当前窗口'],
    ['Enter','打开当前组件的设置'],['空格','切换音乐播放或番茄钟计时'],
    ['← / →','切歌、切换月份或翻看照片与壁纸预览'],
  ];
  return head('操作指南','桌面保留日常使用的入口，其他内容可以通过搜索找到。') +
    `<div class="stack">
      <section class="card stack"><h2>从桌面开始</h2>
        <p>把桌面上的文件拖到收件箱。双击使用默认程序打开，右键可固定、打标签或重新定位。拖回桌面可移除引用，其他目录的文件会先预览复制。</p>
        <p>双击标题栏折叠，按住 Shift 拖动暂时关闭吸附。右键标题栏可以对齐到屏幕或选择尺寸，在面板管理中可拖动预览图或输入坐标。合组后点击标签切换，堆叠时点击标题栏的叠层图标。</p>
        <p>真实目录支持进入子文件夹，按住 Ctrl 拖入可复制。文件名冲突时可选择跳过、保留两份或确认覆盖。</p>
      </section>
      <section class="card stack">
        <div class="between"><h2>桌面组件</h2>${go('打开组件中心','widgets','','slim')}</div>
        <p>搜索组件，点“添加”选择尺寸和屏幕。点名称旁的数量查看同类组件。进入“已添加”可修改、停用或移除。</p>
        <p>在“主题与外观”中切换工作区配色会自动保存。调整桌面面板时，点“保存外观”后保留当前预览。</p>
        <p>点音乐封面切换大小，点日历日期安排提醒。拖入程序可添加到快捷启动，多个启动项填写相同组名就能一起启动。</p>
        <p>天气、剪贴板、前台统计和 Windows 最近访问需要在“系统与隐私”单独开启。壁纸轮换需先保存目录，再确认授权。</p>
      </section><section class="card stack"><h2>键盘操作</h2><div>
        ${keys.map(([key,desc])=>`<div class="entry between"><kbd>${key}</kbd><p>${desc}</p></div>`).join('')}
      </div></section>
      <section class="card stack"><h2>命令行</h2><p>在程序所在目录调用可执行文件，文件路径请使用绝对路径。</p>
      <pre>desktop-organizer.exe --widgets
desktop-organizer.exe --search "试卷"
desktop-organizer.exe --add "收件箱" "D:\\资料\\试卷.pdf"
desktop-organizer.exe --layout "默认布局"
desktop-organizer.exe --set theme dark-glass
desktop-organizer.exe --set opacity 182</pre></section>
    </div>`;
}

const pages = {panels:panelsPage,new:newPage,theme:themePage,layouts:layoutsPage,rules:rulesPage,rule:ruleEditor,
  preview:previewPage,widgets:widgetsPage,settings:settingsPage,help:helpPage,search:searchPage,send:sendPage,rename:editTextPage,tag:editTextPage};
function render(keepPosition=false) {
  const main = $('main');
  const scroll = keepPosition ? main.scrollTop : 0;
  const compact = ['search','send','rename','tag'].includes(current);
  document.body.classList.toggle('compact',compact);
  renderNav();
  const body = (pages[current] || panelsPage)();
  main.innerHTML = compact ? body : `<div class="wrap">${body}</div>`;
  main.scrollTop = scroll;
  if (current==='panels') { taskRows(); afterWidgetRender(); bindPlacement(); }
  if (current==='widgets') filterCatalog();
  if (current==='new') explainMode(false);
  if (current==='rule') ruleFields();
  if (current==='preview') planSummary();
  if (current==='search') { $('query').focus(); $('query').select(); }
  if (current==='rename' || current==='tag') {
    const text = $('text-value');
    text.focus();
    const end = current==='rename' ? text.value.lastIndexOf('.') : -1;
    text.setSelectionRange(0,end>0?end:text.value.length);
  }
  if (current==='new') { $('new-title').focus(); $('new-title').select(); }
}
document.addEventListener('submit',event=>{
  event.preventDefault();
  switch (event.target.id) {
    case 'new-form': post('newPanel',{mode:val('mode'),title:val('new-title'),folder:val('folder'),monitor:val('new-monitor'),size:val('new-size')}); break;
    case 'panel-form': savePanel(); break;
    case 'layout-form': post('saveLayout',{name:val('layout-name')}); break;
    case 'rule-form': saveRule(); break;
    case 'text-form': post(current==='rename'?'setName':'setTag',{id:active,path:data.path,value:val('text-value'),single:true}); break;
  }
});
document.addEventListener('click',event=>{
  const b = event.target.closest('button');
  if (!b) {
    const row = event.target.closest('[data-hit]');
    if (row) { selectHit(Number(row.dataset.hit)); runHit(cursor,event.ctrlKey?'location':'open'); }
    return;
  }
  const {page:target,act,id=''} = b.dataset;
  if (target) { page(target,id); return; }
  if (!act) return;
  if (widgetClick(act,id,b)) return;
  switch (act) {
    case 'dismiss': $('modal').close(); break;
    case 'folder': post('chooseFolder',{field:id}); break;
    case 'addTask': addTask(); break;
    case 'removeTask': tasks.splice(Number(id),1); markEdited(); taskRows(); break;
    case 'pickFolder': post('pick',{id,folder:true}); break;
    case 'tabs': case 'stack': post('group',{id,target:val('partner'),stack:act==='stack'}); break;
    case 'workspaceMode':
      if ((id==='dark')!==state.prefs.workspace_dark) post('pref',{key:'workspace_dark',value:id==='dark'});
      break;
    case 'themePreset': displayTheme({...theme,theme:id,auto_contrast:false,...themeDefaults[id]}); break;
    case 'themeDefault': displayTheme(state.defaults); break;
    case 'themeReset': displayTheme(state.look); break;
    case 'saveTheme': cancelAnimationFrame(themeFrame); post('saveTheme',{look:theme}); break;
    case 'template': post('template',{value:id}); break;
    case 'exportLayout': post('exportLayout',{name:val('layout-name')}); break;
    case 'bind': post('bind',{id:val('binding')}); break;
    case 'pull': post('pull',{index:Number(id)}); break;
    case 'upRule': case 'downRule': post('ruleMove',{id,up:act==='upRule'}); break;
    case 'selectPlans': case 'clearPlans':
      data.plans.forEach((p,i)=>$('choose-'+i).checked = act==='selectPlans' && !p.conflict && val('decision-'+i)!=='skip');
      planSummary(); break;
    case 'apply':
      b.disabled = true;
      post('apply',{token:data.token,choices:choices(),auto:on('auto-rules')});
      setTimeout(()=>{if(current==='preview') planSummary();},900);
      break;
    case 'receive': post('receive',{id,copy:on('send-copy')}); break;
    case 'pin': case 'favorite': runHit(Number(id),act); break;
    case 'setFilter': post('setFilter',{id,q:val('query')}); break;
    case 'pluginEnable': post('pluginEnable',{id,value:!state.plugins.find(p=>p.id===id).enabled}); break;
    case 'everything':
      if (val('query').trim()) post('everything',{q:val('query')});
      else { toast('先输入搜索关键词'); $('query').focus(); }
      break;
    case 'pickPref': case 'clearPref': post('pref',{key:id,value:act==='pickPref'}); break;
    default: post(act,{id});
  }
});
document.addEventListener('input',event=>{
  const el = event.target;
  if (el.closest('#panel-form')) markEdited();
  if (el.id==='query') {
    clearTimeout(debounce);
    cursor=0;
    hits=[];
    $('results').replaceChildren();
    $('detail').textContent='';
    debounce = setTimeout(()=>{if (current==='search') post('search',{q:val('query')});},85);
  }
  if (el.id==='snap') $('snap-value').textContent = el.value + ' px';
  if (el.id==='p-color') $('p-auto').checked = false;
  if (el.closest('#look-fields')) updateTheme();
  if (el.dataset.task!=null) tasks[Number(el.dataset.task)].text = el.value;
  if (el.dataset.due!=null) tasks[Number(el.dataset.due)].due = inputTimestamp(el.id);
  widgetInput(el);
  if (el.dataset.axis==='width' || el.dataset.axis==='height') {
    if ($('widget-size')) $('widget-size').value='keep';
  } else if (['widget-size','widget-style'].includes(el.id) && $('place-map') && val('widget-size')!=='keep') {
    for (const id of ['place-width','place-height']) $(id).value=$(id).defaultValue;
  }
  if (el.dataset.axis || ['p-monitor','p-fold','widget-size','widget-style'].includes(el.id)) drawPlacement(el.id==='p-monitor');
});
document.addEventListener('change',event=>{
  const el = event.target;
  if (el.dataset.pref && !el.closest('#look-fields')) post('pref',{key:el.dataset.pref,value:el.checked});
  if (el.dataset.done!=null) { tasks[Number(el.dataset.done)].done=el.checked; taskProgress(); }
  if (el.id==='snap') post('pref',{key:'snap_distance',value:Number(el.value)});
  if (el.id==='mode') explainMode(true);
  if (el.id==='rule-action') ruleFields();
  if (current==='preview') {
    if (el.id.startsWith('decision-')) $('choose-'+el.id.slice(9)).checked = el.value!=='skip';
    planSummary();
  }
});
document.addEventListener('keydown',e=>{
  if (!$('busy').hidden) { e.preventDefault(); return; }
  if (e.isComposing || $('modal').open) return;
  if (current==='panels' && e.ctrlKey && e.key.toLowerCase()==='s') {
    e.preventDefault();
    if (!e.repeat) $('panel-form')?.requestSubmit();
    return;
  }
  if (e.key==='Escape') { e.preventDefault(); post('close'); return; }
  if (e.key==='Enter' && e.target.id==='task-text') { e.preventDefault(); addTask(); return; }
  if (e.key==='Enter' && e.target.id==='city-search') { e.preventDefault(); searchCity(); return; }
  if (current!=='search' || e.target.tagName==='BUTTON') return;
  if (e.key==='ArrowUp' || e.key==='ArrowDown') {
    e.preventDefault();
    selectHit(cursor+(e.key==='ArrowUp'?-1:1));
  } else if (e.key==='Enter') {
    e.preventDefault();
    if (e.altKey && !active && state.prefs.everything_exe) {
      if (val('query').trim()) post('everything',{q:val('query')});
      else toast('先输入搜索关键词');
    } else if (e.shiftKey && active) post('setFilter',{id:active,q:val('query')});
    else runHit(cursor,e.ctrlKey?'location':'open');
  }
});

// 同一时间每个插件最多运行一个 worker。工作线程只接收时间，返回的字符串永远只作纯文本绘制。
const workers = new Map();
function stopWorker(slot) {
  clearTimeout(slot.next);
  clearTimeout(slot.timeout);
  slot.worker?.terminate();
  URL.revokeObjectURL(slot.url);
}
function setPlugins(list) {
  for (const [id,slot] of workers) {
    if (!list.some(p=>p.id===id && p.source===slot.source)) { stopWorker(slot); workers.delete(id); }
  }
  for (const plugin of list) {
    if (workers.has(plugin.id)) continue;
    const source = ['"use strict";self.onmessage=function(e){const run=function(now){\n',plugin.source,
      '\n};self.postMessage(String(run(e.data)).slice(0,768))}'];
    const slot = {source:plugin.source,url:URL.createObjectURL(new Blob(source,{type:'text/javascript'}))};
    workers.set(plugin.id,slot);
    const finish = (text,again)=>{
      if (workers.get(plugin.id)!==slot || !slot.worker) return;
      slot.worker.terminate();
      slot.worker = null;
      clearTimeout(slot.timeout);
      post('widgetResult',{id:plugin.id,text:String(text).slice(0,768)});
      if (again) slot.next = setTimeout(run,5000);
    };
    function run() {
      try {
        const worker = new Worker(slot.url);
        slot.worker = worker;
        worker.onmessage = e => finish(typeof e.data==='string' ? e.data : '组件必须返回文本',true);
        worker.onerror = e => { e.preventDefault(); finish('组件运行失败，请检查脚本。',false); };
        slot.timeout = setTimeout(()=>finish('组件超时，已暂停。',false),1200);
        worker.postMessage(Date.now());
      } catch (error) { post('widgetResult',{id:plugin.id,text:'当前运行时无法启动组件。'}); }
    }
    run();
  }
}
window.chrome.webview.addEventListener('message',event=>{
  const msg = event.data;
  switch (msg.type) {
    case 'page':
      clearTimeout(debounce);
      cancelAnimationFrame(themeFrame);
      if ($('modal').open) $('modal').close();
      $('toast').hidden=true;
      state=msg.state;
      current=msg.page;
      active=msg.id || '';
      editDirty=false;
      editSeq++;
      savingSeq=-1;
      data=msg.data || {};
      theme=null;
      hits=[];
      cursor=0;
      try {
        render();
        post('rendered');
      } catch (error) {
        post('startupError',{reason:'工作区渲染失败。' + String(error.message || error).slice(0,240)});
      }
      break;
    case 'panelDiscarded':
      if (current==='panels' && active===msg.id) {
        editDirty=false;
        editSeq++;
        savingSeq=-1;
      }
      break;
    case 'panelSaved':
      if (current==='panels' && active===msg.id && editSeq===msg.seq) {
        editDirty=false;
        savingSeq=-1;
        render(true);
      }
      break;
    case 'state':
      state=msg.state;
      if (current==='panels' && !state.panels.some(p=>p.id===active)) editDirty=false;
      if (current==='panels' && editDirty && state.panels.some(p=>p.id===active)) renderNav();
      else if (['panels','layouts','rules','settings','widgets','help'].includes(current)) render(true);
      else renderNav();
      break;
    case 'counts':
      for (const item of msg.counts) {
        const p = state.panels.find(p=>p.id===item.id);
        if (p) Object.assign(p,item);
        const label=$(elementId('count',item.id));
        if (p && label) label.textContent=panelSummary(p);
      }
      break;
    case 'update':
      state.update=msg.value;
      if (current==='settings' && $('release-panel')) $('release-panel').innerHTML=updatePanel();
      break;
    case 'workspaceMode':
      state.prefs.workspace_dark = msg.dark;
      workspaceMode(msg.dark);
      break;
    case 'theme': if (current==='theme') displayTheme(msg.look); break;
    case 'cities': cityResults(msg); break;
    case 'widgetPick': applyWidgetPick(msg); break;
    case 'notice': toast(msg.message); break;
    case 'busy':
      $('busy-title').textContent = msg.title;
      $('busy').hidden = !msg.title;
      $('shell').inert = !!msg.title;
      break;
    case 'error':
      toast(msg.message,true);
      if (current==='preview') planSummary();
      if (current==='panels' && savingSeq>=0) { savingSeq=-1; markEdited(); }
      if (current==='settings') render(true);
      break;
    case 'folder': if ($(msg.field)) $(msg.field).value=msg.path; break;
    case 'remote': remoteFiles(msg.files); break;
    case 'results': renderHits(msg); break;
    case 'plugins': setPlugins(msg.plugins); break;
    case 'source': modal(msg.name,msg.source); break;
  }
});
