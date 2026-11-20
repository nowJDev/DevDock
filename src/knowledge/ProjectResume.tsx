// 프로젝트의 재개 근거와 현재 Git 상태를 Codex 요청문으로 조합한다.
import {useEffect,useState} from 'react';
import Dialog from '../components/Dialog';
import type {Api,GitRefreshRecord,ProjectGitState,RemoteGitState} from '../contracts';
import type {KnowledgeApi} from './api';
import type {ProjectAction} from './ProjectActions';
import RequestPreview from './RequestPreview';

interface ResumeDocuments {
 handovers:{path:string;date?:string;previousRemote?:{ref:string;head:string};nextTask?:{id:string;title?:string}}[];
 ledgers:{path:string;kind:'local'|'nas'}[];
 issues:string[];
}

const emptyDocuments:ResumeDocuments={handovers:[],ledgers:[],issues:[]};

function remoteLines(git:ProjectGitState|undefined,refresh:GitRefreshRecord|undefined){
 const attempt=refresh?.result.remote;
 const reference=git?.upstream??git?.remoteBase;
 const baseline=!git?.upstream&&git?.remoteBase;
 const label=baseline?'원격 기준 Git':'원격 Git';
 const current=(remote:RemoteGitState|undefined,identity?:string)=>remote&&git?.state==='ready'&&reference===remote.ref&&git.upstreamIdentity===identity;
 const remote=current(attempt,refresh?.result.upstreamIdentity)?attempt:undefined;
 const last=refresh?.lastSuccess;
 const history=last&&(current(last.remote,last.identity)||git?.state!=='ready')
  ?[`마지막 원격 확인: ${last.remote.ref} ${last.remote.head} (${last.remote.checkedAt})`]:[];
 if(remote?.state==='ok')return [`${label}: ${remote.ref} ${remote.head} (${remote.checkedAt} 확인)`];
 if(remote?.state==='unconfigured'||(git?.state==='ready'&&!reference))return ['원격 Git: 추적 브랜치 미설정'];
 if(remote?.state==='failed'||refresh?.result.state==='unavailable'){
  const target=baseline?`${label}: ${baseline} · `:'';
  return [`원격 확인 실패 (${target}${remote?.checkedAt??refresh?.result.checkedAt})`,...history];
 }
 const retry=baseline?`원격 미확인. 원격 기준 브랜치 ${baseline}의 커밋을 확인해줘.`:'원격 미확인. 현재 원격 브랜치를 다시 확인해줘.';
 return [retry,...history];
}

export default function ProjectResume({api,value,checkGit,refresh,onClose}:{
 api:KnowledgeApi;value:ProjectAction;checkGit:Api['checkProjectGit'];refresh?:GitRefreshRecord;onClose:()=>void;
}){
 const {project,opener}=value;
 const [loaded,setLoaded]=useState<{documents:ResumeDocuments;git?:ProjectGitState}>();
 const [handoverPath,setHandoverPath]=useState('');
 useEffect(()=>{
  let active=true;
  const documents=api.execute<ResumeDocuments>('get_project_resume_documents',{projectId:project.id});
  const git=checkGit?checkGit(project.id,false):Promise.resolve(undefined);
  void Promise.allSettled([documents,git]).then(([docResult,gitResult])=>{
   if(!active)return;
   const documents=docResult.status==='fulfilled'?docResult.value:{...emptyDocuments,issues:['연결된 핸드오버와 작업 원장을 확인하지 못했습니다.']};
   const git=gitResult.status==='fulfilled'?gitResult.value:undefined;
   setLoaded({documents,git});
  });
  return()=>{active=false;};
 },[api,project.id,checkGit]);
 const {documents,git}=loaded??{documents:emptyDocuments,git:undefined};
 const handover=documents.handovers.find(file=>file.path===handoverPath)??documents.handovers[0];
 const previous=handover?.previousRemote;
 const next=handover?.nextTask;
 const prompt=[
  `${project.name} 개발을 이어서 진행해줘.`,
  `작업 폴더: ${project.root}`,
  '',
  handover?`먼저 아래의 인수인계 문서 전체를 읽어줘.\n${handover.path}`:'먼저 이 프로젝트의 최신 핸드오버 문서를 찾아 전체를 읽어줘.',
  previous?`이전 마감에서 확인한 ${previous.ref}: ${previous.head}`:'이전 마감의 기준 커밋은 핸드오버에서 확인해줘.',
  '',
  'DevDock이 확인한 Git 상태를 현재 작업 폴더에서 다시 대조해줘.',
  git?.state==='ready'
   ?`로컬 Git (${git.checkedAt}): ${git.branch??'분리된 HEAD'} · HEAD ${git.head??'커밋 없음'} · 미커밋 변경 ${git.dirty?'있음':'없음'}`
   :`로컬 Git 확인 불가${git?.detail?'. '+git.detail:'.'}`,
  ...remoteLines(git,refresh),
  '',
  documents.ledgers.length?'아래의 작업 원장과 프로젝트 지침을 대조해줘.':'작업 원장을 찾아 프로젝트 지침과 대조해줘.',
  ...documents.ledgers.map(source=>`${source.kind==='nas'?'NAS 진행률 원본':'로컬 작업 원장'}: ${source.path}`),
  next?`인수인계에 명시된 재개 작업은 ${next.id}${next.title?' '+next.title:''}이야. 현재 원장에서 유효한지 확인해줘.`:'현재 작업 원장에 지정된 절차로 다음 작업을 확인해줘.',
  '인수인계에 기록된 막힘을 확인하고, 막히면 원장의 독립 작업을 병행해줘.',
  '',
  '승인된 설계와 작업 원장을 기준으로 개발과 검증을 계속해줘. 독립 작업에는 서브에이전트를 활용하고, 작업 중 1시간마다 인수인계 문서를 저장해줘.',
 ].join('\n');
 return <Dialog title={'이어서 작업 · '+project.name} wide returnFocus={opener} onClose={onClose}>
  {!loaded?<p role="status">핸드오버와 Git 상태를 확인하고 있습니다.</p>:<section className="report-prompt">
   {documents.issues.map(issue=><p key={issue} className="warning-text">{issue}</p>)}
   {documents.handovers.length>1&&<label className="field">핸드오버 문서
    <select value={handover?.path} onChange={event=>setHandoverPath(event.target.value)}>
     {documents.handovers.map(file=><option key={file.path} value={file.path}>{[file.date,file.path].filter(Boolean).join(' · ')}</option>)}
    </select>
   </label>}
   <RequestPreview prompt={prompt} rows={12}/>
  </section>}
 </Dialog>;
}
