<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import type { Uuid } from '#lib/api/types.ts';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import AnalyseImport from '#lib/composants/releves/AnalyseImport.svelte';
	import DepotReleve from '#lib/composants/releves/DepotReleve.svelte';
	import LignesReleve from '#lib/composants/releves/LignesReleve.svelte';
	import ListeImports from '#lib/composants/releves/ListeImports.svelte';
	import ParametragePrelevements from '#lib/composants/prelevements/ParametragePrelevements.svelte';
	import PrelevementsImport from '#lib/composants/prelevements/PrelevementsImport.svelte';
	import ProfilsReleve from '#lib/composants/releves/ProfilsReleve.svelte';
	import ReglesReleve from '#lib/composants/releves/ReglesReleve.svelte';
	import { ROLES_SAISIE, ROLES_TRESORERIE_PARAMETRAGE } from '#lib/contexte-dossier.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	/** Dépôt à analyser : le dernier déposé (ou retrouvé comme doublon). */
	let depotChoisi = $state<Uuid | null>(null);

	const relire = () => invalidateAll();
</script>

<svelte:head>
	<title>Relevés — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Relevés</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="Les relevés n’ont pas pu être chargés." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	{@const peutSaisir = ROLES_SAISIE.includes(contexte.membre.role)}
	{@const peutParametrer = ROLES_TRESORERIE_PARAMETRAGE.includes(contexte.membre.role)}
	<h1>Relevés — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="releves"
		role={contexte.membre.role}
	/>

	<DepotReleve
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		comptes={valeur.comptes}
		regional={contexte.regional}
		compteInitial={valeur.compte}
		peutDeposer={peutSaisir}
		onchoisi={(d) => {
			depotChoisi = d.id;
			void relire();
		}}
	/>

	<AnalyseImport
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		depots={valeur.depots}
		profils={valeur.profils}
		regional={contexte.regional}
		{depotChoisi}
		peutImporter={peutSaisir}
		onimporte={relire}
	/>

	<ListeImports
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		imports={valeur.imports}
		suivant={valeur.importsSuivant}
		comptes={valeur.comptes}
		regional={contexte.regional}
		choisi={valeur.choisi}
	/>

	{#if valeur.detail !== null}
		{#if !valeur.detail.ok}
			<MessageErreur
				erreur={valeur.detail.erreur}
				contexte="Les lignes de l’import n’ont pas pu être lues."
			/>
		{:else}
			{#key `${contexte.dossier}/${valeur.detail.valeur.importe.id}`}
				<LignesReleve
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					importe={valeur.detail.valeur.importe}
					lignes={valeur.detail.valeur.page.lignes}
					suivant={valeur.detail.valeur.page.suivant}
					regional={contexte.regional}
					peutProposer={peutSaisir}
					onmaj={relire}
				/>
			{/key}
		{/if}
	{/if}

	{#if valeur.prelevements !== null}
		{#if !valeur.prelevements.ok}
			<MessageErreur
				erreur={valeur.prelevements.erreur}
				contexte="Les prélèvements de l’import n’ont pas pu être lus."
			/>
		{:else if valeur.detail?.ok}
			{#key `${contexte.dossier}/${valeur.detail.valeur.importe.id}/prelevements`}
				<PrelevementsImport
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					importId={valeur.detail.valeur.importe.id}
					lignes={valeur.prelevements.valeur.reconnaissance.lignes}
					suivant={valeur.prelevements.valeur.reconnaissance.suivant}
					propositions={valeur.prelevements.valeur.propositions}
					regional={contexte.regional}
					peutProposer={peutSaisir}
					onmaj={relire}
				/>
			{/key}
		{/if}
	{/if}

	<ProfilsReleve
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		profils={valeur.profils}
		suivant={valeur.profilsSuivant}
		regional={contexte.regional}
		{peutParametrer}
		onmaj={relire}
	/>

	<ReglesReleve
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		regles={valeur.regles}
		suivant={valeur.reglesSuivant}
		compteAttente={valeur.compteAttente}
		comptes={valeur.comptes}
		plan={valeur.plan}
		tiers={valeur.tiers}
		regional={contexte.regional}
		{peutParametrer}
		onmaj={relire}
	/>

	<ParametragePrelevements
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		comptes={valeur.comptesPrelevement}
		parametrages={valeur.parametrages}
		regles={valeur.regles}
		plan={valeur.plan}
		{peutParametrer}
		onmaj={relire}
	/>
{/if}
