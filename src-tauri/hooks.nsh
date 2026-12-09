!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Installing Microsoft Visual C++ Redistributable..."
  ExecWait '"$INSTDIR\vc_redist.x64.exe" /install /quiet /norestart' $0
  DetailPrint "vc_redist exit code: $0"
  
  ${If} $0 != 0
  ${AndIf} $0 != 3010
  ${AndIf} $0 != 1638
    DetailPrint "تحذير: فشل تثبيت VC++ Redistributable (كود $0)"
  ${EndIf}

  ; طلب المالك 2026-11-24/١١: «التشغيل مع بدء تشغيل ويندوز مفعّل تلقائياً
  ; ولكن نظيفاً مع خيارات التثبيت» — التثبيت نفسه يكتب مفتاح Run بنفس
  ; الاسم وسطر الأمر الذي تكتبه النواة حرفياً (autostart.rs:
  ; VALUE_NAME = "HaramLite" · command_line = "مسار مقتبس" --hidden-start)
  ; فتكون الحقيقة واحدة من اللحظة الأولى بلا نافذة سؤال. والإطفاء من
  ; الإعدادات يبقى حراً (النواة تقرأ الريجستري كمصدر وحيد للحقيقة).
  ; عند التحديث التلقائي (`$UpdateMode = 1`) نحترم اختيار المستخدم السابق ولا نعيد فرض المفتاح.
  ${If} $UpdateMode <> 1
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HaramLite" '"$INSTDIR\${MAINBINARYNAME}.exe" --hidden-start'
    DetailPrint "HaramLite: enabled with Windows startup (remove any time in settings)"
  ${EndIf}

  ; تسجيل مضيف Native Messaging فوراً بعد التثبيت والتحديث (خاصةً بعد عزل HL_ISOLATE_AND_KILL)
  ; ليعمل التكامل مع المتصفح افتراضياً وتتمكن الإضافة من كشف وجود البرنامج حتى قبل أول تشغيل.
  DetailPrint "HaramLite: registering browser Native Messaging host..."
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --register-native-host' $1
  DetailPrint "HaramLite: register-native-host exit code: $1"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; الإزالة تنظّف مفتاحها — لا قيمة Run تشير إلى تنفيذيٍّ محذوف (نفس صنف
  ; العطب الذي بلاغه المالك في مدخل 0.2.8 الميت).
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HaramLite"
  DetailPrint "HaramLite: startup entry removed"
!macroend

; مالك 2026-11-24/١٣ (الجزء الحي المقيس): سباقُ الإزالة — كرومُ يعيد إشعال
; مضيف الإضافة أثناء حذف الملفات (فحص القالب بالاسم يقتل مرة وينام 500ms
; فتعيد الإضافةُ الاتصال خلالها فيقفل الملف ويُفشل المزيل صامتاً فيعلن
; التثبيتُ القادم "Unable to uninstall!"). العلاج البنيوي في مقطع الإزالة
; نفسه: **عزل الإضافة أولاً** (حذف مانيفست المضيف ومفاتيحه الأربعة فلا
; يستطيع أي متصفح إشعال المضيف جديد) ثم قتلٌ بثلاث جولات بفواصل تكسر
; أي إشعال متبقٍّ — والانقطاع هنا مقصود (المستخدم يزيل التطبيق).
; عزل الإضافة وقتل النسخ العاملة — مشترك بين إزالة نسخة سابقة أثناء التثبيت (reinst_uninstall)
; ومقطع الإزالة نفسه (NSIS_HOOK_PREUNINSTALL) حتى تنجح ترقية النسخ السابقة (0.2.8 وما قبلها)
; التي لم تحمل بعد هذا الخطاف داخل مزيلها القديم.
!macro HL_ISOLATE_AND_KILL
  DetailPrint "HaramLite: عزل الإضافة قبل الإزالة (لا إشعال جديد للمضيف)..."
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\com.harammute.haramlite"
  DeleteRegKey HKCU "Software\Chromium\NativeMessagingHosts\com.harammute.haramlite"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\com.harammute.haramlite"
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\com.harammute.haramlite"
  Delete "$LOCALAPPDATA\com.harammute.haramlite\native-host\com.harammute.haramlite.json"
  Delete "$LOCALAPPDATA\com.harammute.haramlite\native-host\com.harammute.haramlite.firefox.json"
  DetailPrint "HaramLite: إغلاق النسخ العاملة (ثلاث جولات ضد إعادة الإشعال)..."
  StrCpy $R9 0
  ${Do}
    nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
    Pop $R0
    ${If} $R0 <> 0
      ${ExitDo}
    ${EndIf}
    nsis_tauri_utils::KillProcessCurrentUser "${MAINBINARYNAME}.exe"
    Pop $R0
    Sleep 1500
    IntOp $R9 $R9 + 1
  ${LoopWhile} $R9 < 3
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; في التحديث المباشر (/UPDATE) يتجاوز المثبّت reinst_uninstall، لذا نعزل المضيف ونقتل العمليات هنا.
  ${If} $UpdateMode = 1
    !insertmacro HL_ISOLATE_AND_KILL
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro HL_ISOLATE_AND_KILL
!macroend
