# The native crash filter (CrashFilter.swift). PostHog's Swift package comes
# with posthog-react-native-plugin, which builds it into the shared products
# folder; the include path lets this pod import it.
Pod::Spec.new do |s|
  s.name           = 'ArakunCrash'
  s.version        = '1.0.0'
  s.summary        = 'Keeps only the crash in the native crash reports Arakun sends'
  s.author         = 'Arakun'
  s.license        = 'AGPL-3.0'
  s.homepage       = 'https://github.com/ArakunAI/arakun'
  s.platforms      = { :ios => '17.0' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.dependency 'posthog-react-native-plugin'
  s.source_files = 'CrashFilter.swift'
  s.pod_target_xcconfig = { 'SWIFT_INCLUDE_PATHS' => '$(inherited) $(PODS_CONFIGURATION_BUILD_DIR)' }
end
