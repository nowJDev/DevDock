// 프로젝트 순서를 편집하고 원장의 리비전에 맞춰 저장합니다.
import {useState} from 'react';
import {ArrowDown,ArrowUp} from 'lucide-react';
import type {Api,Registry} from '../contracts';
import Dialog from './Dialog';

export default function ProjectOrderDialog({api,registry,returnFocus,onClose,onSaved}:{
  api:Api;
  registry:Registry;
  returnFocus:HTMLElement|null;
  onClose:()=>void;
  onSaved:()=>Promise<void>;
}){
  const [base,setBase]=useState(registry);
  const original=base.projects.filter(project=>!project.archived);
  const [projects,setProjects]=useState(()=>registry.projects.filter(project=>!project.archived));
  const [position,setPosition]=useState('');
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState('');
  const [conflict,setConflict]=useState(false);
  const changed=projects.some((project,index)=>project.id!==original[index]?.id);

  function move(index:number,step:-1|1){
    const next=index+step;
    if(busy||next<0||next>=projects.length)return;
    const ordered=[...projects];
    [ordered[index],ordered[next]]=[ordered[next],ordered[index]];
    setProjects(ordered);
    setPosition(ordered[next].name+' · '+(next+1)+'번째');
  }
  async function save(){
    if(busy||!changed||conflict)return;
    setBusy(true);
    setError('');
    try{
      await api.mutate({entity:'project',action:'reorder',value:{projectIds:projects.map(project=>project.id)}},base.revision);
      await onSaved();
    }catch(e){
      const message=String(e).replace(/^Error: /,'');
      const stale=message==='revision conflict';
      setConflict(stale);
      setError(stale?'프로젝트 목록이 변경되었습니다. 최신 목록을 불러온 뒤 순서를 다시 정해 주세요.':message);
    }finally{setBusy(false);}
  }
  async function reload(){
    if(busy)return;
    setBusy(true);
    try{
      const current=await api.registry();
      setBase(current);
      setProjects(current.projects.filter(project=>!project.archived));
      setPosition('');
      setConflict(false);
      setError('');
    }catch(e){setError(String(e).replace(/^Error: /,''));}
    finally{setBusy(false);}
  }
  return <Dialog title="프로젝트 순서 변경" returnFocus={returnFocus} onClose={()=>{if(!busy)onClose();}}>
    <ol className="project-order-list" aria-label="프로젝트 표시 순서">{projects.map((project,index)=><li key={project.id}>
      <span>{project.name}</span>
      <div className="source-actions">
        <button type="button" className="icon-button" aria-label={project.name+' 위로'} aria-disabled={busy||index===0}
          onClick={()=>move(index,-1)}><ArrowUp size={16} aria-hidden="true"/></button>
        <button type="button" className="icon-button" aria-label={project.name+' 아래로'} aria-disabled={busy||index===projects.length-1}
          onClick={()=>move(index,1)}><ArrowDown size={16} aria-hidden="true"/></button>
      </div>
    </li>)}</ol>
    {position&&<span className="sr-only" role="status">{position}</span>}
    {error&&<p role="alert" className="alert error">{error}</p>}
    <div className="modal-actions">
      <button type="button" className="subtle-button" disabled={busy} onClick={onClose}>취소</button>
      {conflict&&<button type="button" className="subtle-button" disabled={busy} onClick={()=>void reload()}>최신 목록 불러오기</button>}
      <button type="button" className="primary-button" disabled={busy||!changed||conflict} onClick={()=>void save()}>{busy?'처리 중…':'저장'}</button>
    </div>
  </Dialog>;
}
