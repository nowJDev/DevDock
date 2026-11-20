// 읽기 전용 Codex 요청문과 클립보드 복사 결과를 표시한다.
import {useEffect,useRef,useState,type ReactNode} from 'react';
import {Copy} from 'lucide-react';

export default function RequestPreview({prompt,rows,actions}:{prompt:string;rows:number;actions?:ReactNode}){
 const field=useRef<HTMLTextAreaElement>(null);
 const [clipboard,setClipboard]=useState<{prompt:string;ok:boolean}>();
 const copied=clipboard?.prompt===prompt?clipboard.ok:undefined;
 useEffect(()=>setClipboard(undefined),[prompt]);
 async function copy(){
  try{
   await navigator.clipboard.writeText(prompt);
   setClipboard({prompt,ok:true});
  }catch{
   if(field.current?.value===prompt){
    field.current.focus();
    field.current.select();
   }
   setClipboard({prompt,ok:false});
  }
 }
 return <>
  <label className="field">Codex 요청문<textarea ref={field} value={prompt} readOnly rows={rows}/></label>
  {copied===false&&<p role="alert" className="alert error">자동 복사에 실패했습니다. 선택한 요청문을 Ctrl+C로 복사해 주세요.</p>}
  <div className="modal-actions">
   {actions}
   {copied&&<span className="small" role="status">요청문을 복사했습니다.</span>}
   <button type="button" className="primary-button" onClick={()=>void copy()}><Copy size={15} aria-hidden="true"/>복사</button>
  </div>
 </>;
}
