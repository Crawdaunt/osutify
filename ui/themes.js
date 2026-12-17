const themes=(()=>{
  const get=id=>document.getElementById(id)
  const motifs={
    none:['Без декора',''],
    moon:['Луна','<path fill="currentColor" d="M22 2A15 15 0 1 0 30 22A14 14 0 0 1 22 2Z"/><path fill="#fff" d="m25 6 1.4 4.5L31 12l-4.6 1.5L25 18l-1.5-4.5L19 12l4.5-1.5Z"/>'],
    orbit:['Планета','<circle cx="16" cy="16" r="11" fill="currentColor"/><ellipse cx="16" cy="16" rx="16" ry="4" transform="rotate(-20 16 16)" stroke="#fff" stroke-width="2" fill="none"/>'],
    note:['Ноты','<path fill="currentColor" d="M9 7 28 3V23a5 4 0 1 1-3-3.7V10l-13 3v13a5 4 0 1 1-3-3.7Z"/>'],
    bolt:['Молния','<path fill="currentColor" d="M15 1h13L18 13h10L6 32l7-15H4Z"/>'],
    cat:['Кот','<path fill="currentColor" d="M3 16 4 3l9 6h6l9-6 1 13Q34 29 16 29T3 16"/><path stroke="#302335" stroke-width="2.4" stroke-linecap="round" fill="none" d="M10 16v2m12-2v2m-9 3q2 2 3 0 1 2 3 0"/>'],
    snow:['Снежинки','<g fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round">'+
      [0,60,120].map(a=>'<path transform="rotate('+a+' 16 16)" d="M16 2V30M11 5L16 10L21 5M11 27L16 22L21 27"/>').join('')+'</g>'],
    bloom:['Сакура',Array.from({length:5},(_,i)=>'<path fill="currentColor" transform="rotate('+i*72+' 16 16)" d="M16 17Q6 6 14 2L16 5L18 2Q26 6 16 17"/>').join('')+'<circle cx="16" cy="16" r="3.5" fill="#ffda79"/>'],
    sun:['Солнце','<path fill="currentColor" d="M16 0L20 7L28 4L25 12L32 16L25 20L28 28L20 25L16 32L12 25L4 28L7 20L0 16L7 12L4 4L12 7Z"/><circle cx="16" cy="16" r="8" fill="#ffad3f" stroke="#fff5ce" stroke-width="1.5"/>'],
    leaf:['Клён','<path fill="currentColor" d="M16 0L20 8L24 6L22 15L27 10L28 14L32 13L30 19L32 20L23 24L24 27L17 25L17 32H15V25L8 27L9 24L0 20L2 19L0 13L4 14L5 10L10 15L8 6L12 8Z"/><path d="M16 25V10M8 17L16 22L24 17" stroke="#903b224f" stroke-width="1.5" fill="none"/>'],
    pumpkin:['Тыквы','<path fill="#94c15e" d="M13 11L16 1L23 2L18 6L17 11Z"/><path fill="currentColor" d="M16 8C36 1 36 33 16 29C-4 33-4 1 16 8Z"/><path fill="#351632" d="M6 17L10 11L14 17ZM18 17L22 11L26 17ZM6 20L12 22L13 20L16 23L19 20L20 22L26 20Q16 32 6 20"/>'],
    star:['Звёзды','<path fill="currentColor" d="M16 0Q18 14 32 16Q18 18 16 32Q14 18 0 16Q14 14 16 0Z"/><path fill="white" d="M27 1L28 5L32 6L28 7L27 11L26 7L22 6L26 5Z"/>'],
    heart:['Сердца','<path fill="currentColor" d="M16 29C-12 10 8 -4 16 9C24 -4 44 10 16 29Z"/>']
  }
  const presets=[
    ['default','Без оформления','none','#ff80ab','#0c0c10',18],
    ['classic','Классика','none','#ffda44','#171223',30],
    ['winter','Зима','snow','#aceaff','#143f69',30],
    ['spring','Весна','bloom','#ffb9da','#752551',30],
    ['summer','Лето','sun','#ffdf61','#006e79',30],
    ['autumn','Осень','leaf','#ffae52','#74311d',30],
    ['halloween','Хэллоуин','pumpkin','#ff912e','#35144e',30],
    ['night','Звездопад','star','#c6aeff','#221b65',30],
    ['love','Валентинка','heart','#ff789e','#871336',30],
    ['midnight','Лунная ночь','moon','#ffdf99','#141938',38,'star'],
    ['orbit','Орбита','orbit','#9dd6fb','#373157',32,'moon'],
    ['jazz','Джаз-клуб','note','#f0b976','#492319',42,'none'],
    ['storm','Гроза','bolt','#a1ffda','#103338',36,'bolt'],
    ['cat','Кошачьи сны','cat','#e7bdff','#512949',27,'heart']
  ].map(([id,name,motif,accent,tint,shade,rightMotif=motif])=>({id,name,motif,accent,tint,shade,rightMotif,iconSize:23,iconOpacity:90}))

  const custom=JSON.parse(localStorage.designs||'[]')
  for(const t of custom){
    t.rightMotif??=t.motif
    t.iconSize??=23
    t.iconOpacity??=100
  }
  const keys=['tint','accent','motif','rightMotif','shade','iconSize','iconOpacity']
  const sides=['motif','rightMotif']
  const byId=id=>[...presets,...custom].find(t=>t.id===id)||presets[0]
  let active=byId(localStorage.design),draft,track
  function symbol(key){
    return '<svg viewBox="0 0 32 32" aria-hidden="true">'+motifs[key][1]+'</svg>'
  }
  // Pair each emblem with a small detail that follows the edge of the artwork.
  const accents={
    snow:'<path d="M3 32l2.2 4.7L10 39l-4.8 2.2L3 46l-2.2-4.8L-4 39l4.8-2.3zM28 4l1 3 3 1-3 1-1 3-1-3-3-1 3-1z"/>',
    bloom:'<path d="M0 43Q14 38 7 28Q0 30 0 43M27 6Q30 15 37 10Q33 4 27 6"/>',
    sun:'<path d="M0 32q6-5 12 0t12 0M0 37q6-5 12 0t12 0" fill="none" stroke="currentColor" stroke-width="1.6"/>',
    leaf:'<path d="M2 42Q17 36 11 28Q1 28 2 42M27 10Q31 3 40 6Q35 13 27 10"/>',
    pumpkin:'<path d="M23 10q5-6 10-1l1-2 2 2q2-6 10-5-6 2-4 7-5-1-5 4-6-4-9 0 1-6-5-5"/>',
    star:'<path d="M2 41l3-6 3.5-1.5L5 32l-3-6-1 6-4 1.5L1 35zM22 4l3 5 5 2-5 1-3 6-1-6-5-1 5-2z"/>',
    heart:'<path d="M4 40Q-6 31 1 30L4 32Q12 26 10 34ZM31 13Q23 7 29 6L31 8Q36 4 36 9Z"/>'
  }
  function edge(key){
    return '<svg viewBox="0 0 46 46" aria-hidden="true">'+
      '<g transform="translate(-2 2) scale(.74) rotate(-17 16 16)">'+motifs[key][1]+'</g>'+
      '<g fill="currentColor" opacity=".8">'+(accents[key]||'')+'</g></svg>'
  }
  function badge(t,key,small=false){
    const node=document.createElement('span')
    if(key==='rightMotif')node.className='right'
    if(t[key]==='upload'&&t[key+'Image']?.startsWith('data:image/png;base64,')){
      const img=new Image()
      img.alt=''
      img.src=t[key+'Image']
      node.append(img)
    }else if(t[key]!=='none'&&Object.hasOwn(motifs,t[key])){
      node.innerHTML=small?symbol(t[key]):edge(t[key])
    }else return null
    return small?node.firstChild:node
  }
  function decorate(el,t){
    el.style.setProperty('--mini-accent',t.accent)
    el.style.setProperty('--tint',t.tint)
    el.style.setProperty('--shade',t.shade/100)
    const layer=el.querySelector('.ornaments')
    layer.style.setProperty('--emblem',t.iconSize+'px')
    layer.style.opacity=t.iconOpacity/100
    layer.replaceChildren(...sides.map(key=>badge(t,key)).filter(Boolean))
  }
  function picture(img,src){
    const fallback=track?.cover
    const target=src||fallback
    img.onerror=()=>{
      if(fallback && img.getAttribute('src')!==fallback)img.src=fallback
      else img.removeAttribute('src')
    }
    if(!target)img.removeAttribute('src')
    else if(img.getAttribute('src')!==target)img.src=target
  }
  const compact=matchMedia('(max-width: 600px)')
  function render(){
    const mini=compact.matches
    if(mini){
      get('toast').hidden=true
      document.querySelectorAll('dialog[open]').forEach(d=>d.close())
    }
    decorate(get('player'),active)
    picture(get('image'),mini && active.photo)
  }
  compact.onchange=render

  function preview(){
    const sample=get('preview')
    decorate(sample,draft)
    picture(sample.querySelector('img'),draft.photo)
    sample.querySelector('b').textContent=track?.title||'osu!wave'
    sample.querySelector('small').textContent=track?.artist||tr('Мини-плеер')
    sample.querySelector('.sample-speed').textContent=get('miniSpeed').textContent
    sample.querySelector('.sample-controls span:nth-child(3)').innerHTML=get('play').innerHTML
    sample.querySelector('.sample-controls span:first-child').classList.toggle('active',get('shuffle').classList.contains('active'))
    sample.querySelector('.sample-speed').classList.toggle('active',get('miniSpeed').classList.contains('active'))
    get('resetBg').disabled=!draft.photo
    for(const key of ['shade','iconSize','iconOpacity']){
      const control=get(key)
      control.style.setProperty('--progress',100*(control.value-control.min)/(control.max-control.min)+'%')
    }
  }
  function choose(theme){
    draft={...theme}
    const scroll=get('choices').scrollTop
    get('themeStatus').textContent=''
    translate()
    for(const key of keys)get(key).value=draft[key]
    const saved=custom.includes(theme)
    get('themeName').value=saved?theme.name:''
    get('removeTheme').hidden=!saved
    get('choices').replaceChildren()
    for(const t of [presets[0],...custom,...presets.slice(1)]){
      const button=document.createElement('button')
      button.style.setProperty('--color',t.accent)
      const emblem=badge(t,'motif',true)||badge(t,'rightMotif',true)
      if(emblem)button.append(emblem)
      else button.innerHTML=icon('image')
      const name=document.createElement('span')
      name.textContent=custom.includes(t)?t.name:tr(t.name)
      button.append(name)
      button.classList.toggle('selected',t.id===theme.id)
      if(t.id===theme.id)button.insertAdjacentHTML('beforeend',icon('check'))
      button.onclick=()=>choose(t)
      get('choices').append(button)
    }
    get('choices').scrollTop=scroll
    preview()
  }
  function translate(){
    for(const side of sides){
      const select=get(side)
      select.replaceChildren()
      for(const [key,[name]] of Object.entries(motifs))select.add(new Option(tr(name),key))
      if(draft?.[side+'Image'])select.add(new Option(tr('Свой значок'),'upload'))
      if(draft)select.value=draft[side]
    }
  }
  translate()
  for(const key of keys){
    get(key).oninput=()=>{
      get('themeStatus').textContent=''
      draft[key]=get(key).value
      preview()
    }
  }
  get('newTheme').onclick=()=>{
    choose({...presets[0],id:null})
    get('themeName').focus()
  }
  const file=get('iconFile')
  for(const [i,side] of sides.entries()){
    get(i?'rightUpload':'leftUpload').onclick=()=>{
      file.value=''
      file.dataset.side=side
      file.click()
    }
  }
  file.onchange=async()=>{
    const input=file.files[0],side=file.dataset.side,theme=draft
    if(!input)return
    try{
      if(!['image/png','image/jpeg','image/webp'].includes(input.type)||input.size>8*1024*1024)throw Error()
      const bitmap=await createImageBitmap(input)
      try{
        const canvas=document.createElement('canvas')
        canvas.width=canvas.height=96
        const scale=96/Math.max(bitmap.width,bitmap.height)
        const w=bitmap.width*scale,h=bitmap.height*scale
        canvas.getContext('2d').drawImage(bitmap,(96-w)/2,(96-h)/2,w,h)
        if(draft!==theme)return
        draft[side+'Image']=canvas.toDataURL()
        draft[side]='upload'
        get('themeStatus').textContent=''
        translate()
        preview()
      }finally{bitmap.close()}
    }catch{get('themeStatus').textContent=tr('PNG, JPG или WebP до 8 МБ')}
  }
  get('pick').onclick=async()=>{
    const photo=await player.wallpaper()
    if(photo){
      draft.photo=photo
      preview()
    }
  }
  get('resetBg').onclick=()=>{delete draft.photo;preview()}
  function activate(theme){
    active=theme
    localStorage.design=theme.id
    render()
  }
  function save(){
    const old=custom.find(t=>t.id===draft.id)
    const name=get('themeName').value.trim()||tr('Моя тема')+' '+(custom.length+1)
    const replace=old && name===old.name
    const saved={...draft,name,id:replace?old.id:crypto.randomUUID()}
    const next=replace?custom.map(t=>t===old?saved:t):[...custom,saved]
    try{localStorage.designs=JSON.stringify(next)}
    catch{get('themeStatus').textContent=tr('Недостаточно места');return}
    custom.splice(0,custom.length,...next)
    if(saved.id===active.id)activate(saved)
    choose(saved)
    get('themeStatus').textContent=tr('Сохранено')
    get('choices').querySelector('.selected').scrollIntoView({block:'nearest'})
    return saved
  }
  get('saveTheme').onclick=save
  get('removeTheme').onclick=()=>{
    const i=custom.findIndex(t=>t.id===draft.id)
    if(i===-1)return
    custom.splice(i,1)
    localStorage.designs=JSON.stringify(custom)
    if(active.id===draft.id)activate(presets[0])
    choose(active)
  }
  get('apply').onclick=()=>{
    const original=byId(draft.id)
    const changed=[...keys,'motifImage','rightMotifImage','photo'].some(k=>String(draft[k])!==String(original[k]))
    const name=get('themeName').value.trim()
    const theme=changed || (name && name!==original.name)?save():original
    if(!theme)return
    activate(theme)
    get('studio').close()
  }
  get('themes').onclick=()=>{
    choose(active)
    get('studio').showModal()
    get('choices').querySelector('.selected').scrollIntoView({block:'nearest'})
  }
  return {translate,setTrack(t){
    track=t
    render()
    if(get('studio').open)preview()
  }}
})()
