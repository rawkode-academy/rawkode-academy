package flux

import (
	"strings"
	"testing"

	kustomizev1 "github.com/fluxcd/kustomize-controller/api/v1"
	"github.com/fluxcd/pkg/apis/meta"
	sourcev1 "github.com/fluxcd/source-controller/api/v1"
	metav1 "k8s.io/apimachinery/pkg/apis/meta/v1"
)

func TestObserverBundleRevision(t *testing.T) {
	digest := "sha256:" + strings.Repeat("a", 64)
	const url = "oci://example.invalid/platform"
	ready := metav1.Condition{Type: "Ready", Status: metav1.ConditionTrue, ObservedGeneration: 2}
	var repo sourcev1.OCIRepository
	repo.Generation = 2
	repo.Spec.Reference = &sourcev1.OCIRepositoryRef{Digest: digest}
	repo.Spec.URL = url
	repo.Status.ObservedGeneration = 2
	repo.Status.Artifact = &meta.Artifact{Revision: "release@" + digest}
	repo.Status.Conditions = []metav1.Condition{ready}
	var ks kustomizev1.Kustomization
	ks.Generation = 2
	ks.Spec.Path = "./"
	ks.Spec.SourceRef = kustomizev1.CrossNamespaceSourceReference{Kind: "OCIRepository", Name: clusterConfigName}
	ks.Status.ObservedGeneration = 2
	ks.Status.Conditions = []metav1.Condition{ready}
	ks.Status.LastAppliedRevision = repo.Status.Artifact.Revision
	if !reconciled(&repo, &ks, url, digest) {
		t.Fatal("rejected matching artifact")
	}
	for _, change := range []func(*sourcev1.OCIRepository, *kustomizev1.Kustomization){
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) { r.Generation++ },
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) { r.Status.Artifact = nil },
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) { r.Spec.Reference.Tag = "latest" },
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) {
			k.Status.LastAppliedRevision = "previous"
		},
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) {
			k.Status.Conditions[0].ObservedGeneration--
		},
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) { k.Spec.SourceRef.Namespace = "other" },
		func(r *sourcev1.OCIRepository, k *kustomizev1.Kustomization) {
			r.Status.Artifact.Revision = "previous"
			k.Status.LastAppliedRevision = "previous"
		},
	} {
		r, k := repo.DeepCopy(), ks.DeepCopy()
		change(r, k)
		if reconciled(r, k, url, digest) {
			t.Fatal("accepted stale or unexpected observer policy")
		}
	}
}
