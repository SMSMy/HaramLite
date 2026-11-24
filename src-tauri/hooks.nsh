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
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HaramLite" '"$INSTDIR\${MAINBINARYNAME}.exe" --hidden-start'
  DetailPrint "HaramLite: enabled with Windows startup (remove any time in settings)"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; الإزالة تنظّف مفتاحها — لا قيمة Run تشير إلى تنفيذيٍّ محذوف (نفس صنف
  ; العطب الذي بلاغه المالك في مدخل 0.2.8 الميت).
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HaramLite"
  DetailPrint "HaramLite: startup entry removed"
!macroend
