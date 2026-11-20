// 프로젝트마다 보고, NAS 탐색기와 문서 업데이트를 독립적으로 연다.
import {useEffect,useState} from 'react';
import {ClipboardList,FolderOpen,FilePenLine,Play} from 'lucide-react';
import Dialog from '../components/Dialog';
import type {Project} from '../contracts';
import type {KnowledgeApi} from './api';
import type {DocumentSource,ReportProfile} from './contracts';
import type {DocumentSettingsRequest} from './DocumentSettings';
import DailyReport from './DailyReport';
import PublishReview from './PublishReview';
import RequestPreview from './RequestPreview';

export type Action = 'report'|'resume'|'open'|'publish';
export type ProjectAction = {action:Action;project:Pick<Project,'id'|'name'|'root'>;opener:HTMLElement};
const actions = [
  {action:'report',icon:ClipboardList,label:'일일보고'},
  {action:'resume',icon:Play,label:'이어서 작업'},
  {action:'open',icon:FolderOpen,label:'NAS 문서 열기'},
  {action:'publish',icon:FilePenLine,label:'문서 업데이트'},
] as const;
export function ProjectActions({project,onAction}:{
  project:ProjectAction['project'];onAction:(value:ProjectAction)=>void;
}){
  return <div className="project-actions" role="group" aria-label={project.name+' 문서 작업'}>
    {actions.map(({action,label,icon:Icon})=><button className="subtle-button" key={action} type="button"
      aria-label={project.name+' '+label} onClick={event=>onAction({action,project,opener:event.currentTarget})}>
      <Icon size={14} aria-hidden="true"/>{label}
    </button>)}
  </div>;
}
export function ProjectActionDialog({api,value,onClose,onSettings,onProgressSettings}:{
  api:KnowledgeApi;value:ProjectAction&{action:Exclude<Action,'resume'>};onClose:()=>void;onSettings:(request:DocumentSettingsRequest)=>void;
  onProgressSettings?:(projectId:string)=>void;
}){
  const {action,project,opener}=value;
  const openSettings=(sourceId?:string)=>onSettings({projectId:project.id,location:action==='report'?'local':'nas',sourceId});
  const [sources,setSources]=useState<DocumentSource[]|null>(null);
  const [sourceId,setSourceId]=useState(''),[shortcut,setShortcut]=useState('root');
  const [busy,setBusy]=useState(false),[error,setError]=useState('');
  const [showPublish,setShowPublish]=useState(false);
  useEffect(()=>{
    if(action==='report')return;
    let active=true;
    void Promise.all([api.config(),api.execute<ReportProfile>('get_report_profile',{projectId:project.id}).catch(()=>null)]).then(([config,profile])=>{
      if(!active)return;
      const options=config.sources.filter(s=>s.projectId===project.id&&s.scope==='project'&&s.location==='nas'&&s.enabled&&!s.archived);
      setSources(options);
      setSourceId(options.find(s=>s.sourceId===profile?.defaultNasFolderSourceId)?.sourceId??options[0]?.sourceId??'');
    },e=>{if(active)setError(String(e).replace(/^Error: /,''));});
    return()=>{active=false;};
  },[api,action,project.id]);
  const folder=sources?.find(source=>source.sourceId===sourceId);
  const prompt=folder?[
    'NAS 경로에 문서 업데이트.',
    '프로젝트명: '+project.name,
    '프로젝트 경로: '+project.root,
    '문서경로: '+folder.root,
  ].join('\n'):'';
  if(action==='report')return <DailyReport api={api} project={project} returnFocus={opener} onClose={onClose} onSettings={openSettings}/>;
  if(action==='publish'&&showPublish&&sources?.length)return <PublishReview api={api} project={project} sources={sources}
    opener={opener} defaultSourceId={sourceId} onClose={onClose} onSettings={openSettings}
    onProgressSettings={onProgressSettings?()=>onProgressSettings(project.id):undefined}/>;
  return <Dialog title={(action==='open'?'NAS 문서 열기':'문서 업데이트')+' · '+project.name} returnFocus={opener} onClose={onClose} wide={action==='publish'}>
    {error&&<p className="alert error" role="alert">{error}</p>}
    {!sources&&!error&&<p role="status">NAS 문서 연결을 불러오는 중입니다.</p>}
    {sources?.length===0&&<>
      <p>이 프로젝트에 연결한 NAS 문서 폴더가 없습니다.</p>
      <div className="modal-actions"><button className="primary-button" onClick={()=>openSettings()}>문서 연결 설정 열기</button></div>
    </>}
    {action==='publish'&&folder&&<section className="report-prompt">
      {sources&&sources.length>1&&<label className="field">NAS 문서 폴더<select value={sourceId} onChange={e=>setSourceId(e.target.value)}>
        {sources.map(source=><option key={source.sourceId} value={source.sourceId}>{source.root}</option>)}
      </select></label>}
      <RequestPreview prompt={prompt} rows={5} actions={
        <button type="button" className="text-button" onClick={()=>setShowPublish(true)}>NAS 게시·복구 관리</button>
      }/>
    </section>}
    {action==='open'&&!!sources?.length&&<form onSubmit={e=>{
      e.preventDefault();setBusy(true);setError('');
      void api.execute('open_project_nas_folder',{projectId:project.id,sourceId,shortcut})
        .then(onClose,e=>setError(String(e).replace(/^Error: /,''))).finally(()=>setBusy(false));
    }}>
      <label className="field">NAS 문서 폴더<select disabled={busy} value={sourceId} onChange={e=>setSourceId(e.target.value)}>
        {sources.map(source=><option value={source.sourceId} key={source.sourceId}>{source.root}</option>)}
      </select></label>
      <label className="field">바로가기<select disabled={busy} value={shortcut} onChange={e=>setShortcut(e.target.value)}>
        <option value="root">전체 폴더</option><option value="dailyLog">일자별 작업기록</option>
        <option value="checklist">개발 진행 체크리스트</option><option value="review">검토·검증 결과</option>
      </select></label>
      <div className="modal-actions"><button className="primary-button" disabled={busy}>
        {busy?'폴더 연결 확인 중':'탐색기에서 열기'}
      </button></div>
    </form>}
  </Dialog>;
}
