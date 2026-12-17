const shelf=(()=>{
  const playlists=JSON.parse(localStorage.playlists||'[]')
  let selected,adding,editing,confirmDelete=false,localOnly=false,scroll=0
  let collections=[],collectionSearch='',collectionsLoaded=false
  const group=()=>['owc','profile','playlists','collections'].includes(filter)?filter:'Все'
  const personal=()=>filter==='playlists'&&!!selected
  const save=()=>{localStorage.playlists=JSON.stringify(playlists)}
  const has=(p,t)=>p.songs.some(row=>music.key(row)===music.key(t))
  function add(p,t){
    if(!has(p,t))p.songs.push(music.ref(t))
    save()
    toast(tr('Добавлено в плейлист')+' · '+p.name)
    if(filter==='playlists')render(true)
  }
  function edit(p,t){
    editing=p
    adding=t
    confirmDelete=false
    $('listHeading').textContent=tr(p?'Изменить плейлист':'Создать плейлист')
    $('listName').value=p?.name||''
    $('listName').setCustomValidity('')
    $('deleteList').textContent=tr('Удалить плейлист')
    $('deleteList').hidden=!p
    $('nameList').showModal()
    $('listName').focus()
  }
  function choose(t){
    if(!t)return
    if(!playlists.length)return edit(null,t)
    adding=t
    $('songLabel').textContent=t.title
    $('myLists').replaceChildren()
    for(const p of playlists){
      const b=tag('button',p.name)
      const added=has(p,t)
      b.disabled=added
      b.insertAdjacentHTML('beforeend',icon(added?'check':'plus'))
      b.onclick=()=>{$('chooseList').close();add(p,t)}
      $('myLists').append(b)
    }
    $('chooseList').showModal()
  }
  function open(p){
    if(p&&!selected)scroll=$('landing').scrollTop
    if(filter==='collections')collectionSearch=$('query').value
    localOnly=false
    selected=p
    $('query').value=''
    render()
  }
  function matches(){
    const root=$('matches'),q=$('findSong').value.trim().toLowerCase()
    root.replaceChildren()
    const songs=q?all.filter(t=>[t.title,t.artist,t.mapper].join(' ').toLowerCase().includes(q)):all
    let offset=0
    function more(){
      const used=new Set(selected.songs.map(music.key))
      for(const t of songs.slice(offset,offset+60)){
        const b=tag('button','','ranking')
        const thumb=tag('span','','thumb'),meta=tag('div','','meta')
        if(t.cover){
          const img=new Image()
          img.alt=''
          img.loading='lazy'
          img.src=t.cover
          img.onerror=()=>img.remove()
          thumb.append(img)
        }
        meta.append(tag('div',t.title),tag('small',t.artist))
        b.disabled=used.has(music.key(t))
        b.append(thumb,meta)
        b.insertAdjacentHTML('beforeend',icon(b.disabled?'check':'plus'))
        b.onclick=()=>{
          if(!has(selected,t))add(selected,t)
          b.disabled=true
          b.lastChild.outerHTML=icon('check')
        }
        root.append(b)
      }
      offset+=60
    }
    root.scrollTop=0
    more()
    root.onscroll=()=>{
      if(offset<songs.length&&root.scrollHeight-root.scrollTop-root.clientHeight<150)more()
    }
    if(!root.childElementCount)root.append(tag('p',tr('Треков не найдено')))
  }
  function remove(t){
    selected.songs=selected.songs.filter(row=>music.key(row)!==music.key(t))
    save()
    if(t.playlist===selected)queue=queue.filter(row=>row.playlist!==selected||music.key(row)!==music.key(t))
    render(true)
  }
  function button(t){
    const removeHere=personal()
    const b=tournaments.button(removeHere?'close':'addTrack',removeHere?'Убрать из плейлиста':'В плейлист',()=>removeHere?remove(t):choose(t))
    b.classList.add('playlistAction')
    return b
  }
  function tile(root,p,resolve,details){
    const button=tag('button','','playlistTile')
    const sleeve=tag('div','','mosaic')
    for(const row of p.songs.slice(0,p.songs.length>=4?4:1)){
      const track=resolve(row)
      const cell=tag('span','','thumb')
      if(track?.cover){
        const img=new Image()
        img.alt=''
        img.loading='lazy'
        img.src=track.cover
        img.onerror=()=>img.remove()
        cell.append(img)
      }
      sleeve.append(cell)
    }
    const meta=tag('div','','meta')
    meta.append(tag('div',p.name),tag('small',details))
    button.append(sleeve,meta)
    if(filter==='collections')button.append(tag('small',p.source))
    button.insertAdjacentHTML('beforeend',icon(filter==='collections'?'chevron':'list'))
    button.onclick=()=>open(p)
    root.append(button)
  }
  function gallery(root){
    const heading=tag('div','','shelfHeading')
    const create=tag('button',tr('Создать плейлист'),'accent')
    create.insertAdjacentHTML('afterbegin',icon('plus'))
    create.onclick=()=>edit()
    heading.append(tag('h2',tr('Плейлисты')),create)
    root.append(heading)
    if(!playlists.length){
      const empty=tag('div','','emptyShelf')
      empty.innerHTML=icon('addTrack')
      empty.append(tag('p',tr('Нажмите на значок рядом с треком, чтобы добавить его в плейлист.')))
      root.append(empty)
    }
    const resolve=music.index(all)
    for(const p of playlists)tile(root,p,resolve,tr('Треки')+' · '+p.songs.length)
  }
  function syncCollections(lists,byPath){
    collectionsLoaded=true
    collections=lists.map(c=>({...c,songs:c.songs.map(audio=>byPath.get(audio)).filter(Boolean)}))
      .sort((a,b)=>collator.compare(a.name,b.name))
    if(filter==='collections'&&selected){
      selected=collections.find(c=>c.id===selected.id)
      if(!selected)$('query').value=collectionSearch
    }
  }
  function collectionGallery(root){
    const q=$('query').value.trim().toLowerCase()
    const matches=collections.filter(c=>c.name.toLowerCase().includes(q))
    $('count').textContent=matches.length.toLocaleString(language())
    for(const c of matches){
      const counts=tr('Треки')+' '+c.songs.length.toLocaleString(language())+'  ·  '+tr('Карт в osu!')+' '+c.count.toLocaleString(language())
      tile(root,c,t=>t,counts)
    }
    if(matches.length)return
    if(collections.length)return root.append(tag('p',tr('Коллекции не найдены')))
    const empty=tag('div','','emptyShelf')
    empty.innerHTML=icon('collections')
    empty.append(tag('p',tr(!collectionsLoaded&&busy?'Читаем карты…':'Здесь появятся коллекции из osu!stable и osu!lazer. Создавайте и изменяйте их в игре.')))
    const folders=tag('button',tr('Папки'),'pink')
    folders.onclick=()=>$('settings').click()
    empty.append(folders)
    root.append(empty)
  }
  function layout(preserve){
    const page=group(),lib=page==='Все',owc=tournaments.active()
    const landing=!lib&&!owc&&!selected,game=page==='collections',browsing=game&&landing
    for(const b of document.querySelectorAll('nav button'))b.classList.toggle('active',b.dataset.page===page)
    $('profileMenu').classList.toggle('active',page==='profile')
    for(const b of document.querySelectorAll('#sources button'))b.classList.toggle('active',b.dataset.filter===filter)
    $('landing').hidden=!landing
    $('list').hidden=landing
    $('sources').hidden=!lib
    $('pool').hidden=!owc
    document.querySelector('.line').hidden=landing&&!game
    document.querySelector('.search').hidden=landing&&!game
    $('query').placeholder=tr(browsing?'Поиск по коллекциям':'Трек, исполнитель или маппер')
    $('landing').classList.toggle('collectionGallery',browsing)
    $('collectionInfo').hidden=!game||landing
    if(game&&selected){
      $('collectionInfo').textContent=selected.source+'  ·  '+tr('Карт в osu!')+' '+selected.count.toLocaleString(language())+
        (selected.missing?'  ·  '+tr('Не найдено на диске')+' '+selected.missing.toLocaleString(language()):'')
    }
    $('sort').hidden=!lib
    $('back').hidden=lib||landing
    $('playList').hidden=lib||landing
    $('editList').hidden=!personal()
    $('addSongs').hidden=!personal()
    $('localOnly').hidden=!selected||game
    $('localOnly').setAttribute('aria-pressed',String(localOnly))
    $('importMap').hidden=game||!!selected
    $('refresh').hidden=!game&&!!selected
    $('downloads').hidden=game||!!selected||!hasDownloads
    let heading=tr('Библиотека')
    if(game)heading=selected?.name??tr('Коллекции')
    else if(owc)heading=tournaments.title()
    else if(selected)heading=personal()?selected.name:tr(selected.name)
    $('libraryTitle').textContent=heading
    $('libraryTitle').title=$('libraryTitle').textContent
    if(landing){
      const root=$('landing')
      const y=preserve?root.scrollTop:0
      root.replaceChildren()
      if(page==='owc')tournaments.gallery(root)
      if(page==='playlists')gallery(root)
      if(game)collectionGallery(root)
      if(page==='profile')account.draw(root,open)
      root.scrollTop=y
    }
    return landing
  }
  function tracks(){
    if(filter==='fav'){
      const local=all.filter(t=>fav.has(music.key(t)))
      const keys=new Set(local.map(music.key))
      const remaining=Object.values(previewLikes).filter(row=>!keys.has(music.key(row)))
      return local.concat(remaining.map(music.index(all)).filter(Boolean))
    }
    if(!selected)return all
    if(filter==='collections')return selected.songs
    const resolve=music.index(all)
    return selected.songs.map(row=>{
      const t=resolve(row)
      if(t)t.playlist=selected
      return t
    }).filter(t=>t&&(!localOnly||t.source!=='превью'))
  }
  async function navigate(page,query=''){
    filter=page
    selected=null
    $('query').value=query
    tournaments.reset()
    if(page==='owc')await tournaments.prepare()
    render()
  }
  function init(){
    $('home').onclick=()=>navigate('Все')
    document.querySelectorAll('[data-page]').forEach(b=>b.onclick=()=>navigate(b.dataset.page))
    document.querySelectorAll('[data-filter]').forEach(b=>b.onclick=()=>{
      if(group()!=='Все')return navigate(b.dataset.filter)
      filter=b.dataset.filter
      render()
    })
    $('saveTrack').onclick=()=>choose(current)
    $('newList').onclick=()=>{$('chooseList').close();edit(null,adding)}
    $('editList').onclick=()=>edit(selected)
    $('addSongs').onclick=()=>{
      $('findSong').value=''
      matches()
      $('pickSongs').showModal()
      $('findSong').focus()
    }
    $('findSong').oninput=matches
    $('pickSongs').onclose=()=>{
      $('matches').onscroll=null
      $('matches').replaceChildren()
    }
    $('localOnly').onclick=()=>{localOnly=!localOnly;render()}
    $('back').onclick=async()=>{
      const y=tournaments.active()?tournaments.previous():scroll
      await navigate(group(),filter==='collections'?collectionSearch:'')
      $('landing').scrollTop=y
    }
    $('playList').onclick=()=>{
      if(!visible.length)return
      queue=visible
      historyStack=[]
      select(visible[0],true)
    }
    $('deleteList').onclick=()=>{
      if(!confirmDelete){
        confirmDelete=true
        $('deleteList').textContent=tr('Удалить навсегда?')
        return
      }
      playlists.splice(playlists.indexOf(editing),1)
      save()
      $('nameList').close()
      open(null)
    }
    $('listName').oninput=()=>$('listName').setCustomValidity('')
    $('nameList').querySelector('form').onsubmit=e=>{
      e.preventDefault()
      const name=$('listName').value.trim()
      if(!name||playlists.some(p=>p!==editing&&p.name.toLowerCase()===name.toLowerCase())){
        $('listName').setCustomValidity(tr('Введите другое название'))
        return $('listName').reportValidity()
      }
      const p=editing||{songs:[]}
      p.name=name
      if(!editing)playlists.push(p)
      save()
      $('nameList').close()
      if(adding)add(p,adding)
      else open(p)
    }
  }
  return {init,layout,tracks,button,group,personal,navigate,syncCollections,emptyList:()=>personal()&&!selected.songs.length}
})()
