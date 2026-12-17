const tournaments=(()=>{
  let catalogue,fetching,year,working,offline=false,scroll=0
  const get=id=>document.getElementById(id)
  const rounds={'Grand Finals':'Гранд-финал','Finals':'Финал','Semifinals':'Полуфинал',
    'Quarterfinals':'Четвертьфинал','Round of 16':'1/8','Round of 32':'1/16',
    'Group stage':'Групповой этап','Qualifiers':'Квалификация','3rd Place Playoffs':'За 3-е место'}
  const round=s=>{const [key,n]=s.split(' week ');return tr(rounds[key]||key)+(n?' · '+n:'')}
  const edition=y=>'OWC '+(y<4?'#':'')+y
  const active=()=>filter==='owc'&&!!year
  const choices=(id,items,value)=>{
    const select=get(id)
    select.replaceChildren(...items.map(([id,text])=>new Option(text,id)))
    if(items.some(([id])=>String(id)===value))select.value=value
  }
  async function prepare(){
    if(!catalogue){
      fetching??=player.catalogue()
      catalogue=await fetching
    }
    return catalogue
  }
  function options(){
    if(!catalogue||!active())return
    const entries=catalogue.filter(t=>t.year===year)
    const stages=[...new Set(entries.map(t=>t.stage))]
    const mods=[...new Set(entries.map(t=>t.mod))]
    choices('stage',[['',tr('Все этапы')],...stages.map(s=>[s,round(s)])],get('stage').value)
    choices('mod',[['',tr('Все моды')],...mods.map(m=>[m,m])],get('mod').value)
    get('onDisk').setAttribute('aria-pressed',String(offline))
  }
  function reset(){
    year=null
    offline=false
    get('stage').value=''
    get('mod').value=''
  }
  function gallery(root){
    root.append(tag('h2','osu! World Cup'))
    if(!catalogue)return
    for(const y of new Set(catalogue.map(t=>t.year))){
      const entries=catalogue.filter(t=>t.year===y)
      const b=tag('button','','edition'),art=tag('div','','banner'),img=new Image()
      img.loading='lazy'
      img.alt=''
      img.src='assets/owc/'+y+([2017,2014,3,2,1].includes(y)?'.png':'.jpg')
      if(y<2018)art.classList.add('vintage')
      art.append(img)
      const line=tag('div','','editionTitle')
      line.append(tag('b',edition(y)),tag('small',entries.length))
      for(const m of new Set(entries.map(t=>t.mod))){
        const badge=tag('span',m)
        badge.dataset.mod=m
        line.append(badge)
      }
      b.append(art,line)
      b.dataset.year=y
      b.onclick=()=>{scroll=root.scrollTop;year=y;options();render()}
      root.append(b)
    }
  }
  function index(){
    const resolve=music.index(all)
    return row=>({...resolve(row),pool:row})
  }
  function tracks(){
    const stage=get('stage').value,mod=get('mod').value
    return (catalogue||[]).filter(t=>t.year===year&&(!stage||stage===t.stage)&&
      (!mod||t.mod===mod)).map(index()).filter(t=>!offline||t.source!=='превью')
  }
  function button(shape,title,action){
    const b=tag('button')
    b.innerHTML=icon(shape)
    b.title=tr(title)
    b.setAttribute('aria-label',b.title)
    b.onclick=e=>{e.stopPropagation();action()}
    return b
  }
  function decorate(el,t,meta){
    const item=t.pool
    const slot=item.mod+(item.mod==='TB'?'':item.slot)
    el.classList.add('poolRow')
    el.firstChild.textContent=slot
    el.firstChild.dataset.mod=item.mod
    const info=round(item.stage)
    meta.lastChild.textContent=t.artist+' · '+info
    el.title+=' · '+[item.year,round(item.stage),slot].join(' · ')
    el.append(meta,tag('small',tr(t.source),'origin'))
    const open=()=>player.map('site',item.mapId).catch(()=>toast(tr('Не удалось загрузить. Откройте карту на osu! и импортируйте .osz')))
    const site=button('site','Открыть на osu!',open)
    if(t.source==='превью'&&item.downloadable){
      const loading=working===item.mapId
      const download=button(loading?'wait':'import',loading?'Скачивание…':'Скачать карту',()=>install(item))
      if(loading)download.classList.add('loading')
      el.append(download)
    }else if(t.source==='превью'){
      site.title=tr('Открыть страницу карты для скачивания')
      site.setAttribute('aria-label',site.title)
    }
    el.append(site)
  }
  async function install(item){
    if(working)return toast(tr('Уже идёт загрузка'))
    working=item?.mapId||-1
    get('importMap').disabled=true
    if(item){toast(tr('Скачивание…')+' '+item.title);render(true)}
    try{
      const result=await player.map(item?'download':'import',item?.mapId)
      if(result==null)return
      if(!Number.isInteger(result))throw Error()
      get('downloads').hidden=false
      toast(tr('Карта добавлена'))
      await load('install')
    }catch{toast(tr('Не удалось загрузить. Откройте карту на osu! и импортируйте .osz'))}
    finally{working=null;get('importMap').disabled=false;render(true)}
  }
  get('stage').onchange=get('mod').onchange=()=>render()
  get('onDisk').onclick=()=>{offline=!offline;options();render()}
  get('importMap').onclick=()=>install()
  get('downloads').onclick=()=>player.map('folder')
  return {prepare,gallery,reset,title:()=>edition(year),previous:()=>scroll,tracks,options,active,decorate,index,button}
})()
