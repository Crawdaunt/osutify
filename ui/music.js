const music=(()=>{
  // A set can have several audio files. Only hide a player's downloaded
  // copy when the game already has the corresponding map or song.
  const label=t=>(t.artist+'|'+t.title).trim().toLowerCase()
  const key=t=>t?.setId?'set:'+t.setId:t?.audio
  function ref(t){
    const {setId,mapId,title,artist,mapper}=t
    return setId?{setId,mapId,title,artist,mapper}:{audio:t.audio,title,artist,mapper}
  }
  function dedupe(tracks){
    const games=new Map(),alias=new Map()
    for(const t of tracks){
      if(!t.setId||!['lazer','stable'].includes(t.source))continue
      if(!games.has(t.setId))games.set(t.setId,[])
      games.get(t.setId).push(t)
    }
    const unique=tracks.filter(t=>{
      if(!t.setId||!['osu!wave','превью'].includes(t.source))return true
      const choice=games.get(t.setId)?.filter(g=>t.source==='превью'||(t.mapId&&g.mapId===t.mapId)||label(g)===label(t))
      const match=choice?.find(g=>g.source==='lazer')||choice?.[0]
      if(!match)return true
      alias.set(t.audio,match)
      return false
    })
    return {unique,alias}
  }
  function index(tracks){
    const byPath=new Map(),maps=new Map(),sets=new Map(),names=new Map()
    for(const t of tracks){
      if(t.source==='превью')continue
      byPath.set(t.audio,t)
      if(t.mapId)maps.set(t.setId+':'+t.mapId,t)
      if(t.setId&&(!sets.has(t.setId)||t.source==='lazer'))sets.set(t.setId,t)
      names.set((t.setId||'')+':'+label(t),t)
    }
    return row=>{
      const local=byPath.get(row.audio)||maps.get(row.setId+':'+row.mapId)||
        names.get(row.setId+':'+label(row))||sets.get(row.setId)||
        (row.setId&&names.get(':'+label(row)))
      if(local)return {...local,ref:row}
      if(!row.setId)return null
      return {...row,source:'превью',ref:row,audio:'https://b.ppy.sh/preview/'+row.setId+'.mp3',
        cover:'https://assets.ppy.sh/beatmaps/'+row.setId+'/covers/cover.jpg'}
    }
  }
  function day(date=new Date()){
    return [date.getFullYear(),date.getMonth()+1,date.getDate()].join('-')
  }
  function record(data,t,seconds,played,mode,date){
    const id=key(t)
    if(!id||t.source==='превью'||seconds<=0)return
    const row=data.tracks[id]??={...ref(t),time:0,plays:0}
    row.time+=seconds
    if(played)row.plays++
    data.modes[mode]=(data.modes[mode]||0)+seconds
    const today=day(date)
    data.days[today]=(data.days[today]||0)+seconds
  }
  function sample(state,position,now,speed,duration){
    const delta=position-state.position
    const elapsed=(now-state.now)/1000
    state.position=position
    state.now=now
    const seconds=Math.min(elapsed,delta/speed)
    if(!Number.isFinite(seconds)||seconds<=0||delta/speed>elapsed+0.75)return
    state.seconds+=seconds
    const played=!state.counted&&state.seconds>=Math.min(30,duration/(2*speed))
    if(played)state.counted=true
    return {seconds,played}
  }
  return {ref,key,dedupe,index,day,record,sample}
})()
if(typeof module!=='undefined')module.exports=music
