// Read osu!'s declarative event format as data only. Animation time is always
// the song's position, so jumping in either direction uses the same lookup.
const storyboard=(()=>{
  const names=['TopLeft','Centre','CentreLeft','TopRight','BottomCentre','TopCentre','Custom','CentreRight','BottomLeft','BottomRight']
  const layers=['Background','Fail','Pass','Foreground','Overlay']
  const widths={F:1,S:1,V:2,M:2,MX:1,MY:1,R:1,C:3,P:1}
  const normalize=s=>s.trim().replace(/^"|"$/g,'').replaceAll('\\','/').replace(/^\.\//,'').toLowerCase()
  function ease(id,x){
    if(x<=0||x>=1||!id)return x
    if(id===1)return x*(2-x)
    if(id===2)return x*x
    const bounce=t=>{
      let p=0,k=0
      if(t>=2.5/2.75){p=2.625/2.75;k=.984375}
      else if(t>=2/2.75){p=2.25/2.75;k=.9375}
      else if(t>=1/2.75){p=1.5/2.75;k=.75}
      return 7.5625*(t-p)**2+k
    }
    const inward=t=>{
      if(id<=14)return t**(2+Math.floor((id-3)/3))
      if(id<=17)return 1-Math.cos(t*Math.PI/2)
      if(id<=20)return 2**(10*t-10)
      if(id<=23)return 1-Math.sqrt(1-t*t)
      if(id<=28)return 2**(10*t-10)*Math.cos((t-1)*Math.PI*2/({26:.6,27:1.2,28:.45}[id]||.3))
      if(id<=31)return t*t*(2.70158*t-1.70158)
      return 1-bounce(1-t)
    }
    const kind=id===26||id===27?1:id>=28?(id+1)%3:id%3
    if(kind===0)return inward(x)
    if(kind===1)return 1-inward(1-x)
    return x<.5?inward(x*2)/2:1-inward(2-2*x)/2
  }
  function parse(text){
    const sprites=[],variables=new Map()
    let item,video,bg,group,commands=0
    function add(c){
      if(++commands>500000)throw Error('Storyboard too complex')
      item.start=Math.min(item.start,c.start)
      item.end=Math.max(item.end,c.end)
      const channels=item.channels
      ;(channels[c.type]??=[]).push(c)
    }
    function flush(){
      if(!group)return
      const {start,count,list}=group
      const length=list.reduce((n,c)=>Math.max(n,c.end),0)
      if(length)for(let i=0;i<count;i++){
        const offset=start+i*length
        for(const c of list)add({...c,start:c.start+offset,end:c.end+offset})
      }
      group=null
    }
    for(let line of text.split(/\r?\n/)){
      if(!line||line.startsWith('//'))continue
      if(line.startsWith('$')){
        const i=line.indexOf('=')
        if(i>1)variables.set(line.slice(0,i),line.slice(i+1))
        continue
      }
      const level=line.match(/^[ _\t]*/)[0].length
      if(level<2)flush()
      line=line.trim().replace(/^_+/,'').replace(/\$[\w]+/g,s=>variables.get(s)??s)
      if(!level){
        item=null
        const videoLine=line.match(/^(?:Video|1),(-?\d+),("[^"]+"|[^,]+)/i)
        if(videoLine){video={name:normalize(videoLine[2]),offset:+videoLine[1]};continue}
        const background=line.match(/^(?:Background|0),\d+,("[^"]+"|[^,]+)/i)
        if(background){bg=normalize(background[1]);continue}
        const m=line.match(/^(Sprite|Animation|4|6),([^,]+),([^,]+),("[^"]+"|[^,]+),(.+)$/)
        if(!m)continue
        const layer=layers.indexOf(layers[+m[2]]||m[2])
        if(layer===1||layer<0)continue
        const origin=names[+m[3]]||m[3]
        const [x,y,frames,delay,loop]=m[5].split(',')
        item={name:normalize(m[4]),layer,x:+x,y:+y,
          ax:origin.includes('Right')?1:origin.includes('Left')?0:.5,
          ay:origin.includes('Bottom')?1:origin.includes('Top')?0:.5,
          frames:Math.min(4096,+frames||0),delay:Math.max(1,+delay||1),once:loop==='LoopOnce',
          start:Infinity,end:-Infinity,channels:Object.create(null)}
        if(sprites.length>40000)throw Error('Sprite count')
        sprites.push(item)
        continue
      }
      if(!item)continue
      const [type,a,b,d,...values]=line.split(',')
      if(type==='L'){group={start:+a,count:Math.min(10000,+b),list:[]};continue}
      if(type==='T'){group={start:0,count:0,list:[]};continue}
      if(!Object.hasOwn(widths,type))continue
      const n=widths[type],duration=d?Number(d)-Number(b):0
      if(!Number.isFinite(duration)||!Number.isFinite(+b)||values.length<n)continue
      for(let j=0;j===0||j+n<values.length;j+=n){
        const start=+b+duration*j/n,end=start+duration
        const first=values.slice(j,j+n).map(Number)
        const last=values.length>=j+2*n?values.slice(j+n,j+2*n).map(Number):first
        const c={type:type==='P'?'P'+values[0]:type,start,end,easing:+a,first,last}
        if(group)group.list.push(c)
        else add(c)
      }
    }
    flush()
    const active=sprites.filter(s=>s.start<=s.end)
    for(const s of active)for(const track of Object.values(s.channels))track.sort((a,b)=>a.start-b.start)
    return {sprites:active.sort((a,b)=>a.layer-b.layer),video,bg}
  }
  function at(track,t){
    let lo=0,hi=track.length
    while(lo<hi){
      const mid=(lo+hi)>>1
      if(track[mid].start<=t)lo=mid+1
      else hi=mid
    }
    return track[Math.max(0,lo-1)]
  }
  function value(c,time,i=0){
    if(time>=c.end)return c.last[i]
    if(time<=c.start)return c.first[i]
    const fraction=ease(c.easing,(time-c.start)/(c.end-c.start))
    return c.first[i]+(c.last[i]-c.first[i])*fraction
  }
  function frame(s,t){
    if(!s.frames)return s.name
    const index=Math.max(0,Math.floor((t-s.start)/s.delay))
    return s.name.replace(/(\.[^.]+)$/,String(s.once?Math.min(index,s.frames-1):index%s.frames)+'$1')
  }
  function paint(ctx,s,t,texture){
    const channels=s.channels
    const get=(k,fallback)=>channels[k]?value(at(channels[k],t),t):fallback
    const flag=k=>{
      if(!channels[k])return false
      const c=at(channels[k],t)
      return t>=c.start&&(c.start===c.end||t<=c.end)
    }
    const opacity=get('F',1)
    if(!(opacity>0))return
    const color=channels.C&&at(channels.C,t)
    const image=texture(frame(s,t),color&&[0,1,2].map(i=>Math.round(value(color,t,i))))
    if(!image)return
    const pos=channels.M&&at(channels.M,t),scale=channels.V&&at(channels.V,t)
    const x=get('MX',pos?value(pos,t):s.x),y=get('MY',pos?value(pos,t,1):s.y)
    const sx=scale?value(scale,t):get('S',1),sy=scale?value(scale,t,1):sx
    if(!sx||!sy)return
    ctx.save()
    ctx.globalAlpha=Math.min(1,opacity)
    if(flag('PA'))ctx.globalCompositeOperation='lighter'
    ctx.translate(x,y)
    if(channels.R)ctx.rotate(get('R',0))
    ctx.scale(flag('PH')?-sx:sx,flag('PV')?-sy:sy)
    ctx.drawImage(image,-s.ax*image.width,-s.ay*image.height)
    ctx.restore()
  }
  return {parse,frame,paint,ease,at,value}
})()
if(typeof module!=='undefined')module.exports=storyboard
