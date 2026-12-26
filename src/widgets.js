// 每个目录条目同时用于组件中心和新建向导。示意图全部在本机生成，不调用组件的数据源。
const catalog = {
  clock:['生活','数字、翻页和指针时钟，支持隐藏秒数。','7daafa','时间 日期 星期'],
  weather:['生活','时钟与实时天气组合，查看七日预报和空气质量。','76cbef','城市 温度 降雨 气象 空气 AQI'],
  music:['娱乐','控制系统播放器，显示封面和本机同步歌词。','d1a8f6','播放暂停 切歌 网易云 QQ音乐 LRC GSMTC'],
  calendar:['生活','按月浏览农历和节日，点击日期安排日程。','e69898','月历 日程 提醒 放假 调休'],
  todo:['效率','直接勾选任务，查看完成进度和截止提醒。','91d7be','任务 清单 截止时间'],
  note:['效率','支持 Markdown、便签配色和跨窗口置顶。','efcb89','笔记 备忘 记事本'],
  focus:['效率','专注、休息和暂停，记录每一轮完成时间。','e9a48e','时间 计时 专注 pomodoro'],
  recent:['效率','快速打开最近使用、修改或收藏的文件。','79cce1','历史 文档 打开 收藏'],
  clipboard:['效率','按需查看历史、收藏文本和重新复制。','b9acee','复制 粘贴 剪切板'],
  launcher:['效率','软件、文件、网址和命令，支持整组启动。','9fb7fe','应用 程序 快捷方式 Dock 开发模式'],
  photos:['娱乐','本机图片轮播，可选拍立得白边或满幅照片。','f5baa8','相册 图片 轮播 本地'],
  countdown:['生活','项目截止、节假日或每年重复的纪念日。','dfb3e7','生日 倒数 日子'],
  monitor:['系统','查看 CPU、GPU、内存、系统盘和实时网速。','88dccc','性能 磁盘 速度 资源'],
  activity:['系统','回顾专注轮次和各应用的前台活跃时长。','b7d796','软件时长 应用 使用时间 专注统计'],
  wallpaper:['系统','在本机相册中预览，经授权后轮换系统壁纸。','8bc6de','桌面 背景 配色 自动取色'],
};

const themeDefaults = {
  'dark-glass':{opacity:182,radius:18,shadow:16,border:1,accent:0x99ceff},
  'light-glass':{opacity:226,radius:18,shadow:14,border:1,accent:0x405dd5},
  minimal:{opacity:255,radius:6,shadow:5,border:0,accent:0xaabbd3},
  aurora:{opacity:196,radius:22,shadow:20,border:1,accent:0x9de5d6},
  clear:{opacity:100,radius:12,shadow:0,border:0,accent:0xaadaff,auto_contrast:true},
  anime:{opacity:151,radius:22,shadow:16,border:1,accent:0xffbede}
};

const galleryFilter = {category:'全部', query:'', kind:''};
let shortcuts = [], cities = [];
const inputTimestamp = id => val(id) ? Math.floor(new Date(val(id)).getTime()/1000) : null;

function sizeSelect(id, keep) {
  const choices = [['small','小号'],['medium','标准'],['large','大号']];
  if (keep) choices.unshift(['keep','保持当前大小']);
  return select(id,choices,keep?'keep':'medium');
}

function widgetPreview(kind) {
  const now = new Date();
  const pad = n=>String(n).padStart(2,'0');
  const time = (large,small)=>`<div class="sample-time"><strong>${large}</strong><small>${small}</small></div>`;
  const bars = heights=>`<div class="sample-graph">${heights.map(n=>`<i style="height:${n}%"></i>`).join('')}</div>`;
  function content() {
    switch(kind) {
      case 'clock': return time(pad(now.getHours())+':'+pad(now.getMinutes()),`${now.getMonth()+1} 月 ${now.getDate()} 日　星期${'日一二三四五六'[now.getDay()]}`);
      case 'weather': return '<div class="sample-sun"><i></i></div>'+time('21°','多云　17° / 24°');
      case 'music': return `<div class="vinyl"></div><div class="sample-track">${bars([20,45,65,38,80,58,95,70,37,58,44,78,40,23])}
        <svg viewBox="0 0 82 20" width="82" height="20" fill="currentColor">
          <path d="M3 4h2v12H3z M15 4v12L5 10z M36 3v14l12-7z M67 4v12l10-6z M77 4h2v12h-2z"/></svg></div>`;
      case 'calendar': {
        const days = Array.from({length:21},(_,i)=>{
          const day = new Date(now.getFullYear(),now.getMonth(),now.getDate()-now.getDay()-7+i);
          return `<i class="${i===now.getDay()+7?'today':''}">${day.getDate()}</i>`;
        });
        return `<div class="sample-days">${[...'日一二三四五六'].map(d=>`<b>${d}</b>`).join('')}${days.join('')}</div>`;
      }
      case 'todo': return `<div class="sample-list"><i>${icon('check')}</i><b></b><i></i><b></b><i></i><b></b></div>`;
      case 'clipboard': case 'note': return '<div class="sample-paper"><b></b><b></b><b></b></div>';
      case 'recent': return `<div class="sample-files">${['W','S','P'].map(letter=>`<i>${letter}</i>`).join('')}</div>`;
      case 'launcher': return `<div class="sample-dock">${['folder','panels','search','theme'].map(item=>`<i>${icon(item)}</i>`).join('')}</div>`;
      case 'monitor': return bars([22,48,55,37,27,70,90,58,72,43,20,44,61,46]);
      case 'activity': return '<i class="sample-ring"></i>'+time('2 h 35 m','今日专注');
      case 'wallpaper': case 'photos': return `<div class="sample-mountain ${kind==='photos'?'white-edge':''}"></div>`;
      case 'focus': return `<div class="sample-timer">${time('25:00','专注')}</div>`;
      case 'countdown': return `<div class="sample-count"><b>1</b><b>2</b><span>天</span></div>`;
      default: return icon('widgets');
    }
  }
  return `<div class="widget-preview ${kind}" style="--hue:#${catalog[kind][2]}" aria-hidden="true">${content()}</div>`;
}

function catalogPage() {
  const instances = state.panels.filter(p=>p.widget);
  const categories = ['全部','效率','生活','系统','娱乐','脚本','已添加'];
  const tabs = categories.map(cat=>btn(cat+(cat==='已添加'?' '+instances.length:''),'widgetTab',cat,
    (galleryFilter.category===cat?'selected ':'')+'slim')).join('');
  const cards = Object.entries(catalog).map(([kind,[category,description,,tags]])=>{
    const count = instances.filter(p=>p.widget===kind).length;
    return `<article class="widget-card" data-category="${category}" data-keywords="${esc([types[kind],tags,kind,description].join(' '))}">
      ${widgetPreview(kind)}
      <div class="widget-info"><div class="between"><div class="widget-name"><h2>${types[kind]}</h2>
        ${count?btn(count,'widgetInstances',kind,'added-link',`aria-label="查看已添加的${types[kind]}，共 ${count} 个" title="已添加 ${count} 个，点击查看"`,'check'):''}</div>
        <button class="add-widget slim" data-page="new" data-id="${kind}" aria-label="添加${types[kind]}">${icon('plus')}添加</button>
      </div><p>${description}</p></div>
    </article>`;
  }).join('');
  const added = instances.map(p=>`<div class="entry" data-category="已添加" data-kind="${esc(p.widget)}"
    data-keywords="${esc([p.title,panelKind(p),p.widget,catalog[p.widget]?.[3]].join(' '))}">
    <i class="dot" style="background:${hex(p.color||state.look.accent)}"></i><div class="grow"><h3>${esc(p.title)}</h3>
    <p>${esc(panelKind(p))} · ${state.hidden?'全局隐藏':p.hidden?'已停用':p.group&&!p.active?'非活动标签':p.collapsed?'已折叠':'显示中'}</p></div>
    <div class="actions">${go('配置','panels',p.id,'slim')}${p.hidden||state.hidden||!p.active||p.collapsed?btn('显示','widgetReveal',p.id,'slim'):btn('停用','hidePanel',p.id,'slim')}
      ${btn('移除','deletePanel',p.id,'danger slim')}</div></div>`).join('');
  return `<div class="catalog-bar"><div class="row" id="widget-tabs" role="group" aria-label="组件分类">${tabs}</div>
    <div class="catalog-search">${icon('search')}${input('widget-search',galleryFilter.query,'搜索组件','search','aria-label="搜索组件"')}</div></div>
    <div id="widget-cards" class="widget-cards">${cards}</div>
    <section class="card" id="added-list" hidden>${added}</section>
    <div class="empty" id="empty-catalog" hidden>没有匹配的组件。${btn('查看全部','widgetReset','','quiet slim')}</div>`;
}

function filterCatalog() {
  const q = galleryFilter.query.trim().toLocaleLowerCase();
  const category = galleryFilter.category;
  const added = category==='已添加';
  let visible=0;
  for (const card of all('[data-keywords]')) {
    const match = added ? card.dataset.category==='已添加' : card.dataset.category!=='已添加' && (category==='全部'||category===card.dataset.category);
    const matchesQuery = galleryFilter.kind ? card.dataset.kind===galleryFilter.kind : card.dataset.keywords.toLocaleLowerCase().includes(q);
    card.hidden = !match || !matchesQuery;
    if (!card.hidden) visible++;
  }
  $('added-list').hidden = !added || !visible;
  $('widget-cards').hidden = added || !visible;
  const scriptSection = $('script-catalog');
  if (scriptSection) {
    let matches = !q || '脚本 javascript 插件'.includes(q);
    const generic = matches;
    for (const row of all('[data-plugin]',scriptSection)) {
      row.hidden = !generic && !row.dataset.plugin.toLocaleLowerCase().includes(q);
      if (!row.hidden) matches = true;
    }
    scriptSection.hidden = !['全部','脚本'].includes(category) || !matches;
    if (!scriptSection.hidden) visible++;
  }
  $('empty-catalog').hidden = visible>0;
  for (const button of all('#widget-tabs button')) {
    button.classList.toggle('selected',button.dataset.id===category);
    button.setAttribute('aria-pressed',String(button.dataset.id===category));
  }
}

function pickLine(id,label,value,mode,placeholder='') {
  const browse = mode==='both'?btn('选文件','selectWidgetFile',id,'slim')+btn('选目录','selectWidgetFolder',id,'slim') :
    btn('浏览…',mode==='file'?'selectWidgetFile':'selectWidgetFolder',id,'slim');
  return `<div class="stack tight"><label for="${id}" class="muted">${esc(label)}</label>
    <div class="row nowrap">${input(id,value,placeholder)}${browse}</div></div>`;
}

function calendarFields(p) {
  const calendar = p.widget==='calendar';
  const when = calendar && data.date ? data.date+'T09:00' : '';
  const holidays = Object.entries(p.options.holidays || {}).map(([day,label])=>day+' '+label).join('\n');
  return `<div class="stack tight"><div class="between"><h3>${calendar?'提醒日程':'待办事项'}</h3>
    <small id="task-progress" aria-live="polite"></small></div>
    <div id="tasks" class="stack tight"></div>
    ${input('task-text','',calendar?'新的日程':'添加下一件事','text','maxlength="320"')}
    <div class="row nowrap">${input('task-due',when,'','datetime-local','aria-label="提醒时间"')}${btn('添加','addTask')}</div>
    <p>${calendar?'日程需要时间，点月历上的日期可直接添加。':'可选截止时间，点击桌面任务进行勾选。'}提醒按本机时间显示，勾选完成后停止提醒。</p>
    ${calendar?`<details><summary>放假与调休标注</summary>
      ${field('每行写一个日期与名称',`<textarea id="holidays" rows="4" placeholder="2027-01-01 休&#10;2027-01-04 班">${esc(holidays)}</textarea>`)}
      <p>日历显示常见公历及农历节日，实际放假和调休以你填写的标记为准。</p></details>`:''}
  </div>`;
}

function weatherFields(p) {
  const o = p.options, city = o.city || {};
  return `<div class="stack tight">
    ${!state.prefs.weather ? `<div class="notice warn">联网天气已关闭，仍可手动填入城市和坐标。
      ${go('系统与隐私','settings','','slim')}</div>`:''}
    <div class="row nowrap">${input('city-search','','输入城市名或拼音','text','maxlength="64" autocomplete="off"')}
      ${btn('查询城市','citySearch','','slim','id="city-button"'+disabled(!state.prefs.weather))}</div>
    <div id="city-results" class="stack tight" aria-live="polite"></div>
    ${field('城市名称',input('city-name',city.name,'从查询结果选择，也可手动输入'))}
    <div class="grid">${field('纬度',input('city-lat',city.latitude,'−90 至 90','number','step="any" min="-90" max="90"'))}
      ${field('经度',input('city-lon',city.longitude,'−180 至 180','number','step="any" min="-180" max="180"'))}</div>
    <p>天气和空气质量由 Open-Meteo / CAMS 提供，城市来自 GeoNames。约每 30 分钟更新一次，组合时钟显示本机时间。</p>
    <div class="row">${p.options.city?btn('查看天气详情','weatherDetails',p.id,'slim'):''}${btn('清除城市','cityClear','','quiet slim')}</div>
  </div>`;
}

function searchCity() {
  if (!state.prefs.weather) { toast('请先开启联网天气',true); return; }
  if ($('city-button').disabled) return;
  const query = val('city-search').trim();
  if (Array.from(query).length < 2) { toast('请输入至少两个字符',true); return; }
  $('city-button').disabled = true;
  $('city-results').textContent = '正在查询城市…';
  post('cityLookup',{id:active,query});
}

function cityResults(msg) {
  if (!$('city-results') || msg.id!==active) return;
  $('city-button').disabled = !state.prefs.weather;
  if (msg.query!==val('city-search').trim()) return;
  cities = msg.cities || [];
  $('city-results').innerHTML = cities.map((c,i)=>btn(c.name+'   '+c.latitude.toFixed(2)+'°, '+c.longitude.toFixed(2)+'°',
    'citySelect',i,'city-choice slim')).join('') || note(msg.error || '未找到城市，可尝试城市拼音或手动填写经纬度。',true);
}

function setCity(c) {
  $('city-search').value = '';
  $('city-name').value = c.name || '';
  $('city-lat').value = c.latitude ?? '';
  $('city-lon').value = c.longitude ?? '';
  $('city-results').replaceChildren();
  markEdited();
}

function launcherFields(p) {
  shortcuts = (p.options.shortcuts || []).map(s=>({...s,args:[...s.args]}));
  return `<div class="stack">
    <div class="grid">${field('图标尺寸',input('p-icon',p.icon_size,'跟随全局','number','min="24" max="64"'))}
      ${check('frequent','按使用频率排列',p.options.frequent)}</div>
    ${pickLine('icon-pack','图标包目录',p.options.icon_pack,'folder','按启动项名或程序文件名匹配')}
    <p>可将图标放进同一目录，例如 IDEA.png、Code.ico。手动指定的图标优先。</p>
    <div class="between"><h3>启动项与组合</h3>${btn('批量选文件','bulkShortcuts','','slim')}</div>
    <div id="shortcuts" class="stack tight"></div>
    <div class="row">${btn('＋ 新启动项','newShortcut','','slim')}${btn('选择文件夹','bulkFolder','','slim')}</div>
    <p>把程序拖到启动器也能添加。相同组名会生成整组启动按钮，首次点击会展示目标和参数供确认。</p>
    <p>启动参数与布局一起导出，避免在参数或网址中保存密钥。</p>
  </div>`;
}

function shortcutRows(openIndex=-1) {
  const root = $('shortcuts');
  if (!root) return;
  const opened = all('details[open]',root).map(el=>Number(el.dataset.shortcut));
  root.innerHTML = shortcuts.map((s,i)=>`<details class="shortcut" data-shortcut="${i}" ${i===openIndex||opened.includes(i)?'open':''}>
    <summary><span class="ell" id="shortcut-name-${i}">${esc(s.label||'新启动项')}</span></summary>
    <div class="stack tight">
      <div class="grid">
        ${field('显示名称',input('label-'+i,s.label,'例如 终端','text','required maxlength="64"'))}
        ${field('启动组',input('group-'+i,s.group,'例如 开发模式','text','maxlength="32"'))}
      </div>
      ${pickLine('target-'+i,'启动目标',s.target,'both','程序、文件夹、文件或 https://…')}
      ${pickLine('icon-'+i,'自定义图标',s.icon,'file','留空自动获取')}
      ${field('程序参数 · 每行一个，仅支持 .exe',`<textarea id="args-${i}" rows="2">${esc(s.args.join('\n'))}</textarea>`)}
      <div class="actions">${btn('上移','shortcutUp',i,'slim',disabled(!i))}${btn('下移','shortcutDown',i,'slim',disabled(i===shortcuts.length-1))}
        ${btn('删除','shortcutRemove',i,'quiet slim')}</div>
    </div></details>`).join('') || empty('添加程序、网址或文件夹，组成自己的启动台。');
}

function addShortcuts(paths) {
  let last = -1;
  for (const path of paths) {
    if (shortcuts.length>=100) { toast('最多可添加 100 个启动项',true); break; }
    if (path && shortcuts.some(s=>s.target===path)) continue;
    shortcuts.push({label:shortcutLabel(path),target:path,icon:'',group:'',args:[]});
    last=shortcuts.length-1;
  }
  markEdited();
  shortcutRows(last);
  if (last>=0) $('label-'+last).focus();
}
function shortcutLabel(path) {
  return String(path||'').split(/[\\/]/).pop().replace(/\.(lnk|exe|url|bat|cmd)$/i,'').slice(0,64);
}

function widgetEditor(p) {
  const kind = p.widget, o = p.options;
  const styles = {
    clock:[['digital','极简数字'],['flip','翻页时钟'],['analog','指针表盘']],
    weather:[['combined','时钟与天气'],['forecast','天气与预报'],['text','极简文字']],
    music:[['mini','迷你'],['standard','标准'],['immersive','沉浸']],
    recent:[['opened','从整理器打开'],['windows','Windows 最近访问'],['modified','最近修改'],['favorites','我的收藏']],
    photos:[['polaroid','拍立得'],['full','满幅照片']],
    launcher:[['grid','图标网格'],['dock','横向 Dock']],
  };
  const size = !p.group && !p.positionLocked ? field('组件尺寸',sizeSelect('widget-size',true)) : '';
  const style = styles[kind] ? field('显示方式',select('widget-style',styles[kind],o.style)) : '';
  const preferences = () => go('系统与隐私','settings','','slim');
  let content = '';
  switch (kind) {
    case 'clock':
      content = check('seconds','显示秒数',o.seconds);
      break;
    case 'music':
      content = `<div class="row">${check('rotate','播放时旋转封面',o.rotate)}${check('compact','暂停后收起',o.compact_on_pause)}</div>
        ${pickLine('source','本地歌词 · 可选',o.source,'both','选择单个 LRC 文件或歌词目录')}
        <p>点击封面切换形态，沉浸模式同步歌词，拉高面板可看下一句。目录按“歌曲名.lrc”匹配，单个文件固定使用。仅支持接入系统媒体会话的播放器。</p>
        <p>点击进度条可定位到歌曲中间，部分播放器不提供进度或切歌能力。</p>`;
      break;
    case 'weather': content=weatherFields(p); break;
    case 'note':
      content=`<div class="between"><h3>便签内容</h3>${check('pinned','置顶到其他窗口上方',o.pinned)}</div>
        <textarea rows="7" maxlength="8000" id="note" aria-label="便签内容" placeholder="# 今天&#10;- [ ] 一件小事">${esc(p.note)}</textarea>
        <div class="row">${['#ffcb81','#9edbc4','#9bceff','#cbb1ff','#f5aabe'].map(color=>`<button class="color-dab"
          type="button" aria-label="选择 ${color}" style="background:${color}" data-act="noteColor" data-id="${color}"></button>`).join('')}
          <small>便签颜色</small></div>
        <p>支持标题、粗体、斜体、删除线、行内代码、引用、清单和代码块。桌面右上角菱形可以切换置顶。</p>`;
      break;
    case 'todo': case 'calendar': content=calendarFields(p); break;
    case 'focus':
      content=`<div class="grid">${field('专注分钟',input('focus-min',o.focus,'','number','required min="1" max="180"'))}
        ${field('休息分钟',input('rest-min',o.rest,'','number','required min="1" max="60"'))}</div>
        <p>时长从下一轮开始生效。计时结束会提醒，并等待你开始下一轮。隐藏全部面板时计时继续，单独停用组件会暂停。</p>
        <div>${btn('查看专注记录','activityDetails',p.id,'slim')}</div>`;
      break;
    case 'recent':
      content = note('最近修改会合并桌面、文件面板和历史记录中的文件。单击打开，右侧箭头可定位到文件夹。') +
        (state.prefs.windows_recent?'':'<p>Windows 最近访问需单独开启。</p><div>'+preferences()+'</div>');
      break;
    case 'clipboard':
      content = `${note(state.prefs.clipboard_history?'当前保留最近 30 条。点击文本重新复制，点击星标收藏到列表顶部。':
        state.prefs.clipboard?'只显示当前剪贴板预览，历史和收藏可在隐私设置里开启。':'默认关闭，需在系统与隐私中允许读取剪贴板。')}
        <div class="row">${preferences()}${btn('清空组件历史','clearClips','','quiet slim')}</div>`;
      break;
    case 'launcher': content=launcherFields(p); break;
    case 'photos': case 'wallpaper': {
      const wall=kind==='wallpaper';
      content = `${pickLine('source','本地相册',o.source,'folder','选择图片所在目录')}
        ${field('轮换间隔 · 秒，0 表示仅手动切换',input('interval',o.interval,'','number','required min="0" max="86400"'))}
        <p>${wall?'支持 PNG、JPEG 和 BMP，自动轮换至少间隔 60 秒。':'支持 PNG、JPEG、BMP、GIF 静帧和 WebP。最小自动间隔 5 秒。'}只读取本层已下载的图片。</p>`;
      if (wall) content+=`<div class="notice ${p.rotating?'':'warn'}">${p.rotating?'已授权轮换所有屏幕的壁纸，组件折叠或隐藏时暂停。':
        '单击左右箭头只切换预览。先保存目录与间隔，再明确开启轮换。'}</div>
        <div>${btn(p.rotating?'关闭自动换壁纸':'授权自动换壁纸','wallpaperToggle',p.id,'slim')}</div>`;
      break;
    }
    case 'countdown':
      content=`${field('目标日期与时间',input('target-date',localDate(o.target).slice(0,16),'','datetime-local','required'))}
        ${check('annual','每年重复，例如生日或纪念日',o.repeat)}
        <p>把面板名称改成目标名称，到达时会发出本机提醒。</p>`;
      break;
    case 'monitor': content=note('系统盘显示容量使用率，GPU 显示最忙引擎的利用率。计数器不可用时显示横线，网络速率按本机活动接口汇总。'); break;
    case 'activity':
      content=`${note(state.prefs.usage?'正在记录组件可见时的前台应用使用时间。空闲超过一分钟会暂停。':'只统计已完成的专注时段。前台应用记录需单独授权。')}
        <div class="row">${preferences()}${btn('查看本机记录','activityDetails',p.id,'slim')}</div>`;
      break;
    default: content = note('可在组件中心查看脚本内容及启用状态。');
  }
  return `<div class="stack widget-editor">${size||style?`<div class="grid">${size}${style}</div>`:''}${content}</div>`;
}

function readWidget(p) {
  const o = {...p.options};
  if ($('widget-style')) o.style=val('widget-style');
  if ($('source')) o.source=val('source').trim();
  switch (p.widget) {
    case 'clock': o.seconds=on('seconds'); break;
    case 'note': o.pinned=on('pinned'); break;
    case 'music':
      o.rotate=on('rotate');
      o.compact_on_pause=on('compact');
      break;
    case 'weather': {
      const name=val('city-name').trim(), latitude=number('city-lat'), longitude=number('city-lon');
      if (!name && latitude===null && longitude===null) o.city=null;
      else if (!name || latitude===null || longitude===null) throw Error('请从结果中选择城市，或同时填写名称、纬度和经度。');
      else o.city={name,latitude,longitude};
      break;
    }
    case 'calendar':
      o.holidays={};
      for (const row of val('holidays').split(/\r?\n/)) {
        if (!row.trim()) continue;
        const match=row.trim().match(/^(\d{4}-\d\d-\d\d)\s+(.{1,16})$/u);
        if (!match) throw Error('每行使用 YYYY-MM-DD 和节假日名称，中间留一个空格。');
        o.holidays[match[1]]=match[2];
      }
      break;
    case 'focus': o.focus=number('focus-min'); o.rest=number('rest-min'); break;
    case 'photos': case 'wallpaper':
      o.interval=number('interval');
      if (o.interval && o.interval<(p.widget==='photos'?5:60)) throw Error(p.widget==='photos'?'照片轮播间隔至少 5 秒。':'自动换壁纸间隔至少 60 秒。');
      break;
    case 'countdown': o.target=inputTimestamp('target-date'); o.repeat=on('annual'); break;
    case 'recent': break;
    case 'launcher':
      o.frequent=on('frequent');
      o.icon_pack=val('icon-pack').trim();
      o.shortcuts=shortcuts.map((s,i)=>{
        const target=val('target-'+i).trim();
        const label=val('label-'+i).trim();
        if (!label || !target) throw Error('每个启动项都需要显示名称和启动目标。');
        const args=val('args-'+i).split(/\r?\n/).filter(Boolean);
        const original=p.options.shortcuts.find(item=>item.id===s.id);
        const same=original?.target===target && JSON.stringify(original.args)===JSON.stringify(args);
        return {id:same?s.id:'',target,label,group:val('group-'+i).trim(),icon:val('icon-'+i).trim(),args};
      });
      break;
  }
  return o;
}

function afterWidgetRender() {
  if ($('shortcuts')) shortcutRows();
  if ($('task-text') && data.date) $('task-text').focus();
}

function widgetInput(el) {
  if (el.id==='widget-search') { galleryFilter.kind=''; galleryFilter.query=el.value; filterCatalog(); }
  if (el.id==='city-search') $('city-results').replaceChildren();
  if (el.id==='widget-style' && $('widget-size') && val('widget-size')==='keep') $('widget-size').value='medium';
  if (el.closest('#shortcuts')) {
    const [key,n]=el.id.split('-');
    if (!shortcuts[n]) return;
    shortcuts[n][key] = key==='args' ? el.value.split(/\r?\n/) : el.value;
    if (key==='label') $('shortcut-name-'+n).textContent = el.value || '新启动项';
  }
}

function widgetClick(act,id) {
  switch (act) {
    case 'widgetInstances':
      galleryFilter.category='已添加';
      galleryFilter.kind=id;
      galleryFilter.query=types[id] || '';
      $('widget-search').value=galleryFilter.query;
      filterCatalog();
      $('main').scrollTop=0;
      break;
    case 'widgetTab': case 'widgetReset':
      if (galleryFilter.kind || act==='widgetReset') {
        galleryFilter.kind='';
        galleryFilter.query='';
        $('widget-search').value='';
      }
      galleryFilter.category=act==='widgetReset'?'全部':id;
      filterCatalog();
      break;
    case 'widgetReveal': post('activate',{id,reveal:true}); break;
    case 'noteColor': $('p-color').value=id; $('p-auto').checked=false; markEdited(); break;
    case 'citySearch': searchCity(); break;
    case 'cityClear': setCity({}); break;
    case 'citySelect': if (cities[Number(id)]) setCity(cities[Number(id)]); break;
    case 'wallpaperToggle':
      if (editDirty) { toast('请先保存壁纸组件的设置。',true); break; }
      post('wallpaperAuto',{id,value:!state.panels.find(p=>p.id===id)?.rotating}); break;
    case 'selectWidgetFile': case 'selectWidgetFolder':
      post('widgetPick',{field:id,id:active,folder:act==='selectWidgetFolder'}); break;
    case 'bulkShortcuts': case 'bulkFolder':
      post('widgetPick',{field:'bulk',id:active,folder:act==='bulkFolder',multi:true}); break;
    case 'newShortcut': addShortcuts(['']); break;
    case 'shortcutRemove': shortcuts.splice(Number(id),1); markEdited(); shortcutRows(); break;
    case 'shortcutUp': case 'shortcutDown': {
      const n=Number(id), next=n+(act==='shortcutUp'?-1:1);
      if (shortcuts[next]) {
        [shortcuts[n],shortcuts[next]]=[shortcuts[next],shortcuts[n]];
        markEdited();
        shortcutRows(next);
      }
      break;
    }
    default: return false;
  }
  return true;
}

function applyWidgetPick(msg) {
  if (msg.id!==active || !msg.paths?.length) return;
  if (msg.field==='bulk') {
    if ($('shortcuts')) addShortcuts(msg.paths);
    return;
  }
  const field=$(msg.field);
  if (!field) return;
  field.value=msg.paths[0];
  field.dispatchEvent(new Event('input',{bubbles:true}));
  if (msg.field.startsWith('target-')) {
    const label=$('label-'+msg.field.split('-')[1]);
    if (label && !label.value.trim()) {
      label.value=shortcutLabel(field.value);
      label.dispatchEvent(new Event('input',{bubbles:true}));
    }
  }
}
